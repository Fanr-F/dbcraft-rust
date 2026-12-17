# MSSQL 语法整理

> 目的：整理 Microsoft SQL Server / Transact-SQL 的语法参考（词法、查询、DML、DDL、提示、事务、管理语句与函数）。
> 范围：SQL Server 2016 及以上（标注 2017/2019/2022 新增项），以 Microsoft Learn 的 Transact-SQL 参考为准，重点覆盖日常查询、DML、DDL（尤其 `CREATE INDEX` / `ALTER INDEX` / 表选项）、表提示、查询提示、会话 `SET`、事务、控制流与 `DBCC`。
> 约定：`{ A | B }` 为必选其一，`[ ]` 为可选，`[,...n]` 为逗号分隔重复；关键字不区分大小写，标识符大小写取决于排序规则。

---

## 1. 词法与标识符

### 1.1 标识符

| 形式 | 示例 | 说明 |
| --- | --- | --- |
| 常规标识符 | `users`、`order_items` | 以字母、`_`、`@`、`#` 开头；首字符后可含数字、`$` |
| 方括号引用 | `[order details]`、`[a]]b]` | 可含空格与保留字；`]` 用 `]]` 转义 |
| 双引号引用 | `"order details"` | 需 `QUOTED_IDENTIFIER ON`（默认 ON） |
| 变量 | `@id`、`@table_name` | 局部变量/参数；需 `DECLARE` |
| 系统变量 | `@@ROWCOUNT`、`@@IDENTITY`、`@@TRANCOUNT`、`@@ERROR`、`@@VERSION` | 双 `@` 开头，只读 |
| 临时表 | `#tmp`、`##global_tmp` | `#` 本地临时表、`##` 全局临时表 |
| 表变量 | `@t TABLE (...)` | `DECLARE @t TABLE` |
| 表提示/索引提示名 | 不是标识符语法的一部分，见第 6 节 | — |

限定名最多四段：`server.database.schema.object`，常用 `database.schema.object`、`schema.object`。跨库查询常见写法：`OtherDb.dbo.Users`。

### 1.2 字面量

- 字符串：`'text'`，`N'unicode'`；单引号转义为 `''`。
- 数字：整数 `42`、小数 `3.14`、科学计数 `1e3`、货币 `$12.5`。
- 十六进制：`0x1F`。
- 日期时间：`'2026-01-01'`、`'2026-01-01T12:00:00'`（受 `DATEFORMAT`/`LANGUAGE` 影响），推荐 `CONVERT`/`DATETIME2` ISO 格式。
- 注释：`-- 单行`、`/* 多行 */`（可嵌套 `/* /* */ */`）。
- 批处理分隔符：`GO`（仅客户端工具/`sqlcmd` 识别，不是 T-SQL 语句，不能出现在语句中间）。

### 1.3 常用数据类型

- 精确数值：`TINYINT`、`SMALLINT`、`INT`、`BIGINT`、`DECIMAL(p,s)` / `NUMERIC(p,s)`、`MONEY`、`SMALLMONEY`、`BIT`。
- 近似数值：`FLOAT`、`REAL`。
- 日期时间：`DATE`、`TIME`、`DATETIME`、`DATETIME2`、`SMALLDATETIME`、`DATETIMEOFFSET`。
- 字符：`CHAR`、`VARCHAR`、`TEXT`、`NCHAR`、`NVARCHAR`、`NTEXT`。
- 二进制：`BINARY`、`VARBINARY`、`IMAGE`。
- 特殊：`UNIQUEIDENTIFIER`、`XML`、`HIERARCHYID`、`SQL_VARIANT`、`ROWVERSION`/`TIMESTAMP`、`GEOGRAPHY`、`GEOMETRY`。
- 2022+：`JSON` 仍不是内置数据类型（使用 `NVARCHAR(MAX)` + `ISJSON`/`JSON_VALUE` 等）。

---

## 2. 语句总览

| 类别 | 语句 |
| --- | --- |
| 查询 | `SELECT`、`WITH`（CTE）、`VALUES`、`SELECT ... INTO`、`FOR XML` / `FOR JSON`、`OPENJSON`、`OPENROWSET`、`OPENQUERY` |
| DML | `INSERT`、`UPDATE`、`DELETE`、`MERGE`、`TRUNCATE TABLE`、`BULK INSERT`、`READTEXT`/`WRITETEXT`/`UPDATETEXT`（旧） |
| DDL | `CREATE`/`ALTER`/`DROP` + `DATABASE`、`TABLE`、`VIEW`、`INDEX`、`COLUMNSTORE INDEX`、`XML INDEX`、`SPATIAL INDEX`、`PROCEDURE`/`PROC`、`FUNCTION`、`TRIGGER`、`SCHEMA`、`USER`、`ROLE`、`LOGIN`、`SEQUENCE`、`SYNONYM`、`TYPE`、`RULE`、`DEFAULT`、`STATISTICS`、`PARTITION FUNCTION`/`SCHEME`、`ASSEMBLY`、`AGGREGATE`、`CREDENTIAL`、`ENDPOINT` |
| DCL | `GRANT`、`DENY`、`REVOKE` |
| TCL | `BEGIN TRANSACTION`、`COMMIT`、`ROLLBACK`、`SAVE TRANSACTION`、`SET TRANSACTION ISOLATION LEVEL` |
| 会话 | `SET` 选项、`USE`、`EXEC`/`EXECUTE`、`DECLARE`、`PRINT`、`RAISERROR`、`THROW` |
| 控制流 | `BEGIN...END`、`IF...ELSE`、`WHILE`、`BREAK`、`CONTINUE`、`GOTO`、`RETURN`、`WAITFOR`、`TRY...CATCH` |
| 游标 | `DECLARE CURSOR`、`OPEN`、`FETCH`、`CLOSE`、`DEALLOCATE` |
| 管理 | `DBCC`、`BACKUP`、`RESTORE`、`RECONFIGURE`、`SHUTDOWN`、`KILL`、`CHECKPOINT` |

注意：MSSQL 没有 `CALL`（MySQL/MariaDB 调用存储过程用 `CALL`，MSSQL 用 `EXEC`/`EXECUTE`）；没有 `LIMIT`（用 `TOP`、`OFFSET ... FETCH` 或 `ROW_NUMBER()`）；没有 `REPLACE INTO`、没有 `AUTO_INCREMENT`（用 `IDENTITY(seed, increment)`）、没有 `PRAGMA`/`SHOW`/`DESCRIBE`、没有 `GRANT ... TO` 之外的 `REVOKE ... FROM` 语法差异需注意（MSSQL `REVOKE ... FROM` 是合法的）。

---

## 3. 查询（SELECT）

### 3.1 完整语法骨架

```sql
[ WITH common_table_expression [ ,...n ] ]
SELECT [ ALL | DISTINCT ]
       [ TOP ( expression ) [ PERCENT ] [ WITH TIES ] ]
       < select_list >
[ INTO new_table ]
[ FROM { <table_source> } [ ,...n ] ]
[ WHERE <search_condition> ]
[ GROUP BY <group_by_expression> [ ,...n ] ]
    [ WITH { ROLLUP | CUBE } ]
    [ GROUPING SETS ( ... ) ]
[ HAVING <search_condition> ]
[ WINDOW window_name AS ( ... ) [ ,...n ] ]       -- 2022+
[ ORDER BY { order_by_expression [ ASC | DESC ] } [ ,...n ]
    [ OFFSET offset { ROW | ROWS } [ FETCH { FIRST | NEXT } { N | n } { ROW | ROWS } ONLY ] ] ]
[ UNION [ ALL ] | INTERSECT | EXCEPT ]
SELECT ...
[ OPTION ( <query_hint> [ ,...n ] ) ]
[ ; ]
```

注意点：

- 子句顺序固定：`SELECT → FROM → WHERE → GROUP BY → HAVING → ORDER BY → OPTION`；MSSQL 不允许 `GROUP BY ... WHERE ...`。
- `SELECT` 列表项：`*`、`table.*`、`expression [ [ AS ] column_alias ]`、`alias = expression`（旧式）、`column_alias = expression`。
- 表达式可用 `$PARTITION`、`CASE`、`COALESCE`、运算符 `+ - * / %`、`& | ^ ~`、`= <> != < > <= >= !< !> !>`。
- `TOP`：`TOP (n)` 可带变量/表达式；`TOP n PERCENT`；`WITH TIES` 必须配合 `ORDER BY`。
- `OFFSET/FETCH` 必须跟 `ORDER BY`；`OFFSET` 可单独使用返回剩余行；`FETCH NEXT` 等价 `FETCH FIRST`。
- 分页常用：`ORDER BY col OFFSET @skip ROWS FETCH NEXT @take ROWS ONLY`。
- `SELECT ... INTO #tmp` 创建临时表；`INTO` 不能再用于其他目的。

### 3.2 CTE（WITH）

```sql
WITH cte_name [ ( column_name [ ,...n ] ) ] AS
( select_statement )
[ , cte_name2 ... ]
select_statement;

-- 递归 CTE
WITH rcte AS (
    SELECT id, parent_id FROM dbo.nodes WHERE parent_id IS NULL
    UNION ALL
    SELECT n.id, n.parent_id FROM dbo.nodes n JOIN rcte r ON n.parent_id = r.id
)
SELECT * FROM rcte OPTION (MAXRECURSION 100);
```

- CTE 作用域仅限其后的单条语句（可以是 `SELECT`/`INSERT`/`UPDATE`/`DELETE`/`MERGE`）。
- 递归 CTE 使用 `UNION ALL`，可配 `OPTION (MAXRECURSION n)`（默认 100，0 表示无限）。
- MSSQL 的 `WITH` 后没有 `RECURSIVE` 关键字。
- `WITH` 也是表提示、表选项、索引选项、约束检查的关键字，解析时要结合括号/位置区分。

### 3.3 FROM 与表源

```sql
<table_source> ::=
    table_or_view_name [ [ AS ] table_alias ]
      [ WITH ( <table_hint> [ ,...n ] ) ]
  | <joined_table>
  | <derived_table> [ [ AS ] alias [ ( column_alias [ ,...n ] ) ] ]
  | <pivoted_table> / <unpivoted_table>
  | OPENJSON(...) WITH (...)
  | OPENROWSET(...) [ WITH ( ... ) ]
  | OPENQUERY(...) [ AS ] alias
  | VALUES ( ... ) [ AS ] alias ( col [ ,...n ] )
  | table_variable
  | ( SELECT ... ) [ AS ] alias

<joined_table> ::=
    table_source
    { [ INNER | LEFT [ OUTER ] | RIGHT [ OUTER ] | FULL [ OUTER ] ] JOIN table_source
        [ WITH ( <table_hint> [ ,...n ] ) ]
      ON <search_condition>
    | CROSS JOIN table_source
    | CROSS APPLY table_source
    | OUTER APPLY table_source }

-- PIVOT / UNPIVOT
FROM ( SELECT ... ) AS src
PIVOT ( SUM(amount) FOR month IN ([Jan],[Feb],[Mar]) ) AS pvt
```

- `CROSS APPLY` / `OUTER APPLY` 用于表值函数、`OPENJSON`、依赖左侧表的相关子查询。
- 表提示 `WITH (...)` 紧跟表名/别名之后（详见第 6 节），如 `FROM dbo.Orders o WITH (NOLOCK)`、`JOIN dbo.Users u WITH (UPDLOCK) ON ...`。
- 表变量/临时的别名同样可挂表提示（部分提示无效）。
- 旧式逗号连接 `FROM a, b WHERE ...` 仍支持。
- 时态表：`FOR SYSTEM_TIME AS OF '...'`、`BETWEEN ... AND ...`、`ALL`、`FROM ... TO ...`、`CONTAINED IN (...)`。
- 分区提示：`FROM t WITH (NOLOCK)`

### 3.4 GROUP BY / ORDER BY / 集合运算

- `GROUP BY`：列/表达式，支持 `GROUPING SETS`、`CUBE`、`ROLLUP`、`WITH ROLLUP`（旧）。
- `HAVING` 只能跟在 `GROUP BY` 后。
- 集合运算优先级：`INTERSECT` 高于 `UNION`/`EXCEPT`；建议括号明确。
- `ORDER BY` 在集合运算中只能出现一次（在最后），列名须来自第一个 `SELECT` 的列别名。
- `UNION` 去重、`UNION ALL` 不去重；`EXCEPT`、`INTERSECT`。

### 3.5 FOR XML / FOR JSON

```sql
SELECT ... FROM ...
FOR XML { RAW [ ( 'root' ) ] | AUTO | EXPLICIT | PATH [ ( 'root' ) ] }
         [ , ROOT [ ( 'root' ) ] ]
         [ , ELEMENTS [ XSINIL ] ]
         [ , BINARY BASE64 ] [ , TYPE ]
         [ , XMLDATA ]

SELECT ... FROM ...
FOR JSON { AUTO | PATH }
         [ , ROOT [ ( 'root' ) ] ]
         [ , INCLUDE_NULL_VALUES | WITHOUT_ARRAY_WRAPPER ]
```

- `FOR XML` 和 `FOR JSON` 位于 `ORDER BY` 之后、`OPTION` 之前。

### 3.6 SELECT 中的其它常用子句

- `OPTION (...)`：查询提示，见 6.3。
- `INTO new_table`：仅 `SELECT ... INTO`，不能与 `FOR XML` 同用。
- `WAITFOR` 不是查询子句，是独立语句。
- `SELECT` 也可以赋值给变量：`SELECT @x = col FROM ...`；`SET @x = (SELECT ...)`。

---

## 4. DML 语句

### 4.1 INSERT

```sql
[ WITH cte AS (...) ]
INSERT [ TOP ( expression ) [ PERCENT ] ]
[ INTO ] { <object> | rowset_function_limited [ WITH ( <table_hint_limited> [ ,...n ] ) ] }
    [ ( column_list ) ]
    [ <OUTPUT Clause> ]
    { VALUES ( { DEFAULT | NULL | expression } [ ,...n ] ) [ ,...n ]
    | derived_table
    | execute_statement
    | <dml_table_source>
    | DEFAULT VALUES }

-- 批量插入
INSERT [ TOP ( expression ) [ PERCENT ] ] [ INTO ]
    { <object> | rowset_function_limited [ WITH ( <table_hint_limited> [ ,...n ] ) ] }
    [ ( column_list ) ]
    [ <OUTPUT Clause> ]
    FROM { <table_source> } [ ,...n ]

INSERT BULK target_table [ ( column_list ) ] [ WITH ( table_hint ) ]
```

- `OUTPUT INSERTED.*` / `OUTPUT $action, INSERTED.id, DELETED.id` 可配合 `INTO @table`。
- 有 `IDENTITY` 列时默认不可插入值；需 `SET IDENTITY_INSERT dbo.t ON`。
- 多行 `VALUES (...), (...), (...)`（2008+）。
- `DEFAULT VALUES` 插入所有默认值。

### 4.2 UPDATE

```sql
[ WITH cte AS (...) ]
UPDATE [ TOP ( expression ) [ PERCENT ] ]
    { <object> | rowset_function_limited [ WITH ( <table_hint_limited> [ ,...n ] ) ] }
    SET { column_name = { expression | DEFAULT | NULL }
        | { column_name = { expression | DEFAULT | NULL } } [ ,...n ]
        | @variable = expression [ ,...n ]
        | @variable = column = expression [ ,...n ]
        | column_name { .WRITE ( expression , @Offset , @Length ) }
        | column_name = { .WRITE ( ... ) }
        }
    [ <OUTPUT Clause> ]
    [ FROM { <table_source> } [ ,...n ] ]
    [ WHERE <search_condition> ]
```

- `UPDATE alias SET ... FROM table alias JOIN ...` 常见。
- 复合赋值 `+= -= *= /= %= &= |= ^=` 支持。
- `UPDATE ... WITH (ROWLOCK)` 等表提示放在目标表后。
- 无 `WHERE` 时更新全表，执行前 UI 应提示。

### 4.3 DELETE

```sql
[ WITH cte AS (...) ]
DELETE [ TOP ( expression ) [ PERCENT ] ]
    [ FROM ]
    { <object> | rowset_function_limited [ WITH ( <table_hint_limited> [ ,...n ] ) ] }
    [ <OUTPUT Clause> ]
    [ FROM { <table_source> } [ ,...n ] ]
    [ WHERE <search_condition> ]
```

- `DELETE alias FROM dbo.Table alias JOIN ... WHERE ...`；`DELETE FROM dbo.Table WHERE ...`。
- 允许对可更新 CTE/视图执行 `DELETE`。

### 4.4 MERGE

```sql
[ WITH cte AS (...) ]
MERGE [ TOP ( expression ) [ PERCENT ] ] [ INTO ]
    target_table [ WITH ( <table_hint_limited> [ ,...n ] ) ]
    [ [ AS ] target_alias ]
USING <table_source> [ [ AS ] source_alias ]
    ON <merge_search_condition>
[ WHEN MATCHED [ AND <clause_search_condition> ]
    THEN { UPDATE SET ... | DELETE } ]
[ WHEN NOT MATCHED [ BY TARGET ] [ AND ... ]
    THEN INSERT [ ( column_list ) ] { VALUES (...) | DEFAULT VALUES } ]
[ WHEN NOT MATCHED BY SOURCE [ AND ... ]
    THEN { UPDATE SET ... | DELETE } ]
[ <OUTPUT Clause> ]
[ OPTION ( <query_hint> [ ,...n ] ) ]
[ ; ]
```

- 必须以分号结束；至少一个 `WHEN` 子句；`UPDATE`/`DELETE` 只能针对 target，`INSERT` 只针对 not matched。
- `OUTPUT $action, ...` 可返回 `'INSERT'`/`'UPDATE'`/`'DELETE'`。
- 常用并发保护：`USING ... WITH (HOLDLOCK)` 或 `MERGE ... WITH (HOLDLOCK)`。

### 4.5 TRUNCATE TABLE

```sql
TRUNCATE TABLE
    [ database_name. [ schema_name ] . | schema_name. ] table_name
    [ WITH ( PARTITIONS ( { <partition_number> | <range> } [ ,...n ] ) ) ]
```

- 不能用于被外键引用的表；会重置 `IDENTITY`。

---

## 5. DDL 语句

### 5.1 数据库级

```sql
CREATE DATABASE database_name
[ CONTAINMENT = { NONE | PARTIAL } ]
[ ON PRIMARY { <filespec> [ ,...n ] } [ , <filegroup> [ ,...n ] ] ]
[ LOG ON { <filespec> [ ,...n ] } ]
[ COLLATE collation_name ]
[ WITH { DB_CHAINING { ON | OFF } | TRUSTWORTHY { ON | OFF }
       | CATALOG_COLLATION = { DATABASE_DEFAULT | SQL_Latin1_General_CP1_CI_AS } } ]

ALTER DATABASE database_name
{ MODIFY NAME = new_database_name
| COLLATE collation_name
| SET { READ_ONLY | READ_WRITE | SINGLE_USER | RESTRICTED_USER | MULTI_USER
       | RECOVERY { FULL | BULK_LOGGED | SIMPLE }
       | PAGE_VERIFY { CHECKSUM | TORN_PAGE_DETECTION | NONE }
       | ... }
| ADD FILE / ADD LOG FILE / REMOVE FILE / MODIFY FILE ... }

DROP DATABASE [ IF EXISTS ] { database_name | @database_name_var } [ ,...n ]
USE database_name
```

### 5.2 CREATE TABLE

```sql
CREATE TABLE [ database_name . [ schema_name ] . | schema_name . ] table_name
( { <column_definition>
  | <computed_column_definition>
  | <table_constraint>
  | <table_index>
  | <period_definition> } [ ,...n ]
)
[ WITH ( <table_option> [ ,...n ] ) ]
[ ON { filegroup | partition_scheme_name ( column_name ) } ]
[ TEXTIMAGE_ON { filegroup | DEFAULT } ]
[ FILESTREAM_ON { filegroup | partition_scheme_name | "NULL" } ]

<column_definition> ::=
    column_name <data_type>
    [ FILESTREAM ]
    [ COLLATE collation_name ]
    [ SPARSE ]
    [ MASKED WITH ( FUNCTION = 'mask_function' ) ]
    [ [ CONSTRAINT constraint_name ] { DEFAULT constant_expression | NULL | NOT NULL } ]
    [ IDENTITY [ ( seed , increment ) ] [ NOT FOR REPLICATION ] ]
    [ NOT FOR REPLICATION ]
    [ GENERATED ALWAYS AS ROW { START | END } [ HIDDEN ] ]
    [ ROWGUIDCOL ]
    [ <column_constraint> [ ,...n ] ]
    [ ENCRYPTED WITH ( ... ) ]

<computed_column_definition> ::=
    column_name AS computed_column_expression
    [ PERSISTED [ NOT NULL ] ]
    [ [ CONSTRAINT constraint_name ] { PRIMARY KEY | UNIQUE | CHECK | FOREIGN KEY ... } ]

<table_constraint> ::=
    [ CONSTRAINT constraint_name ]
    { PRIMARY KEY [ CLUSTERED | NONCLUSTERED ] ( column [ ASC | DESC ] [ ,...n ] )
        [ WITH ( <index_option> [ ,...n ] ) ]
    | UNIQUE [ CLUSTERED | NONCLUSTERED ] ( column [ ,...n ] )
        [ WITH ( <index_option> [ ,...n ] ) ]
    | FOREIGN KEY ( column [ ,...n ] ) REFERENCES referenced_table ( column [ ,...n ] )
        [ ON DELETE { NO ACTION | CASCADE | SET NULL | SET DEFAULT } ]
        [ ON UPDATE { NO ACTION | CASCADE | SET NULL | SET DEFAULT } ]
    | CHECK [ NOT FOR REPLICATION ] ( logical_expression )
    | DEFAULT constant_expression FOR column_name
    }

<table_option> ::= {
    DATA_COMPRESSION = { NONE | ROW | PAGE } [ ON PARTITIONS ( ... ) ]
  | MEMORY_OPTIMIZED = { ON | OFF }
  | DURABILITY = { SCHEMA_AND_DATA | SCHEMA_ONLY }     -- 仅 memory-optimized
  | SYSTEM_VERSIONING = { OFF | ON [ ( HISTORY_TABLE = ... | DATA_CONSISTENCY_CHECK = ... | HISTORY_RETENTION_PERIOD = ... ) ] }
  | LOCK_ESCALATION = { AUTO | TABLE | DISABLE }
  | XML_COMPRESSION = { ON | OFF }
  | REMOTE_DATA_ARCHIVE = { ON | OFF }
}
```

- 临时表：`CREATE TABLE #tmp (...)`、`CREATE TABLE ##global (...)`；表变量：`DECLARE @t TABLE (...)`（支持主键/唯一/检查/默认，不支持命名约束、`IDENTITY` 有限制等）。
- 计算列默认不持久化；`PERSISTED` 可建索引。
- 约束名在架构内唯一；`PRIMARY KEY` 默认聚集（若表无聚集索引）。
- 时态表：`PERIOD FOR SYSTEM_TIME (row_start, row_end)` + `WITH (SYSTEM_VERSIONING = ON (...))`。

### 5.3 ALTER TABLE

```sql
ALTER TABLE [ database_name . [ schema_name ] . | schema_name . ] table_name
[ WITH { CHECK | NOCHECK } ]
{ ALTER COLUMN column_name
    { [ type_schema_name . ] type_name
        [ ( precision [ , scale ] | MAX ) ]
        [ COLLATE collation_name ]
        [ NULL | NOT NULL ]
        [ SPARSE ]
        [ MASKED WITH ( ... ) ]
        [ ADD | DROP ] { ROWGUIDCOL | PERSISTED }
        | ADD/DROP { NOT FOR REPLICATION | HIDDEN }
    }
| ADD <column_definition> [ ,...n ]
| ADD <computed_column_definition> [ ,...n ]
| ADD <table_constraint> [ ,...n ]
| ADD PERIOD FOR SYSTEM_TIME ( column_name, column_name )
| DROP [ COLUMN ] column_name [ ,...n ] [ WITH ( ONLINE = ON | OFF ) ]   -- 2022+
| DROP CONSTRAINT [ IF EXISTS ] constraint_name [ ,...n ]
| DROP PERIOD FOR SYSTEM_TIME
| DROP COLUMN [ IF EXISTS ] column_name [ ,...n ]
| CHECK [ NOCHECK ] CONSTRAINT { ALL | constraint_name [ ,...n ] }
| { ENABLE | DISABLE } TRIGGER { ALL | trigger_name [ ,...n ] }
| { ENABLE | DISABLE } CHANGE_TRACKING
| { ENABLE | DISABLE } CHANGE_DATA_CAPTURE [ ( option [ ,...n ] ) ]
| { ENABLE | DISABLE } CHANGE_TABLE ...
| SET ( { LOCK_ESCALATION = { AUTO | TABLE | DISABLE }
       | SYSTEM_VERSIONING = { ON ( ... ) | OFF }
       | DATA_COMPRESSION = ... } [ ,...n ] )
| SWITCH [ PARTITION source_partition_number_expression ]
    TO target_table [ PARTITION target_partition_number_expression ] [ WITH ( ... ) ]
| REBUILD [ WITH ( ... ) ]
| REBUILD PARTITION = ALL [ WITH ( ... ) ]
| ADD/DROP CONSTRAINT ... }
```

常见 `ALTER TABLE` 操作：

- `ALTER TABLE dbo.T ADD Col INT NOT NULL DEFAULT 0;`
- `ALTER TABLE dbo.T ADD CONSTRAINT PK_T PRIMARY KEY CLUSTERED (Id);`
- `ALTER TABLE dbo.T DROP CONSTRAINT FK_T_Other;`
- `ALTER TABLE dbo.T DROP COLUMN Col;`
- `ALTER TABLE dbo.T ALTER COLUMN Name NVARCHAR(200) NOT NULL;`
- `ALTER TABLE dbo.T WITH CHECK CHECK CONSTRAINT ALL;`
- `ALTER TABLE dbo.T SWITCH PARTITION 1 TO dbo.T_Archive PARTITION 1;`
- `ALTER TABLE dbo.T REBUILD WITH (DATA_COMPRESSION = PAGE);`

### 5.4 CREATE INDEX（重点）

#### 5.4.1 行存储普通/唯一/筛选/包含列索引

```sql
CREATE [ UNIQUE ] [ CLUSTERED | NONCLUSTERED ] INDEX index_name
    ON <object> ( column_name [ ASC | DESC ] [ ,...n ] )
    [ INCLUDE ( column_name [ ,...n ] ) ]
    [ WHERE <filter_predicate> ]
    [ WITH ( <index_option> [ ,...n ] ) ]
    [ ON { partition_scheme_name ( column_name )
         | filegroup_name
         | DEFAULT } ]
    [ FILESTREAM_ON { filestream_filegroup_name | partition_scheme_name | 'NULL' } ]
[ ; ]

<object> ::=
    { [ database_name. [ schema_name ] . | schema_name. ] table_or_view_name }
```

关键点：

- 索引名在表内唯一；`index_name` 是用户自定义标识符。
- `ON` 后才是表名/视图名。
- 列列表在括号中；每列可 `ASC`（默认）或 `DESC`。
- `INCLUDE` 仅非聚集索引；包含列不能作为键列、不能是 `text`/`ntext`/`image`。
- `WHERE` 过滤索引：谓词只能用简单比较、`IS NULL`、`IN` 等，不能含函数/子查询等；仅非聚集行存储索引。
- 唯一聚集索引可建在可更新视图上（需 `WITH SCHEMABINDING`）。
- `ON partition_scheme_name (column_name)` 或 `ON filegroup_name` / `ON DEFAULT`。
- 例子：
  ```sql
  CREATE UNIQUE NONCLUSTERED INDEX IX_Users_Email
      ON dbo.Users (Email ASC)
      INCLUDE (DisplayName, CreatedAt)
      WHERE Email IS NOT NULL
      WITH (ONLINE = ON, DROP_EXISTING = ON, MAXDOP = 4, DATA_COMPRESSION = PAGE,
            STATISTICS_NORECOMPUTE = ON, OPTIMIZE_FOR_SEQUENTIAL_KEY = ON)
      ON [PRIMARY];
  ```

#### 5.4.2 `<index_option>` 完整选项（`CREATE INDEX ... WITH (...)`）

`WITH ( ... )` 位置在 `WHERE`/`INCLUDE`/列列表之后、`ON filegroup` 之前；选项之间用逗号分隔，形如 `WITH (ONLINE = ON, MAXDOP = 4)`。

| 选项 | 取值/语法 | 说明 |
| --- | --- | --- |
| `PAD_INDEX` | `= { ON \| OFF }` | 中间层索引页按 `FILLFACTOR` 留空；需同时指定 `FILLFACTOR` 才生效 |
| `FILLFACTOR` | `= fillfactor`（1–100） | 叶级页填充百分比 |
| `SORT_IN_TEMPDB` | `= { ON \| OFF }` | 排序中间结果放 `tempdb`（索引构建期间） |
| `IGNORE_DUP_KEY` | `= { ON \| OFF }` | 唯一索引批量插入重复键时忽略重复行而非回滚整条语句（部分场景不可用） |
| `STATISTICS_NORECOMPUTE` | `= { ON \| OFF }` | 不自动更新统计信息（已弃用，推荐 `UPDATE STATISTICS ... WITH NORECOMPUTE`） |
| `STATISTICS_INCREMENTAL` | `= { ON \| OFF }` | 分区表增量统计信息 |
| `DROP_EXISTING` | `= { ON \| OFF }` | 删除并重建同名索引；若索引已存在且 `OFF` 会报错 |
| `ONLINE` | `= { ON \| OFF }` | 在线建/重建索引；`ON` 允许并发读写（部分版本/索引类型限制） |
| `RESUMABLE` | `= { ON \| OFF }` | 在线操作可暂停/恢复（2017+；需 `ONLINE = ON`） |
| `MAX_DURATION` | `= minutes`（整数分钟） | 可恢复在线操作的每次恢复运行时长（配合 `RESUMABLE = ON`） |
| `ALLOW_ROW_LOCKS` | `= { ON \| OFF }` | 允许行锁 |
| `ALLOW_PAGE_LOCKS` | `= { ON \| OFF }` | 允许页锁 |
| `MAXDOP` | `= max_degree_of_parallelism` | 最大并行度；`0` 使用所有可用处理器，`1` 禁用并行 |
| `DATA_COMPRESSION` | `= { NONE \| ROW \| PAGE \| COLUMNSTORE \| COLUMNSTORE_ARCHIVE } [ ON PARTITIONS ( { n \| range } [ ,...n ] ) ]` | 数据压缩；列存储索引专用值；可指定分区 |
| `XML_COMPRESSION` | `= { ON \| OFF } [ ON PARTITIONS (...) ]` | XML 数据压缩（2019+） |
| `OPTIMIZE_FOR_SEQUENTIAL_KEY` | `= { ON \| OFF }` | 优化最后插入页争用（2019+，非聚集 B 树索引） |
| `COMPRESSION_DELAY` | `= { 0 \| delay_minutes }` | 列存储索引进/出增量行组前等待分钟数（2016+） |
| `MEMORY_OPTIMIZED` | `= { ON \| OFF }` | 内存优化表哈希/范围索引（仅内存优化表） |
| `BUCKET_COUNT` | `= bucket_count` | 内存优化哈希索引桶数（2 的幂，`MEMORY_OPTIMIZED = ON` 时） |

取值说明：

- 开关类选项 `ONLINE`、`ALLOW_ROW_LOCKS`、`ALLOW_PAGE_LOCKS`、`SORT_IN_TEMPDB`、`DROP_EXISTING`、`RESUMABLE`、`OPTIMIZE_FOR_SEQUENTIAL_KEY`、`XML_COMPRESSION`、`MEMORY_OPTIMIZED` 等取 `ON` 或 `OFF`；
- `DATA_COMPRESSION` 取 `NONE`、`ROW`、`PAGE`（列存储索引额外可取 `COLUMNSTORE`、`COLUMNSTORE_ARCHIVE`）；
- `MAXDOP`、`FILLFACTOR`、`MAX_DURATION`、`BUCKET_COUNT`、`COMPRESSION_DELAY` 等取数值；
- 一个 `WITH` 内可多个选项：`WITH (ONLINE = ON, DROP_EXISTING = ON, MAXDOP = 2)`。

#### 5.4.3 列存储索引（2012+ / 2016+ / 2022 有序）

```sql
-- 聚集列存储（表上只能有一个，通常是唯一列存储）
CREATE CLUSTERED COLUMNSTORE INDEX index_name
    ON table_name
    [ ORDER ( column_name [ ASC | DESC ] [ ,...n ] ) ]      -- 2022+ 有序
    [ WITH ( <index_option> [ ,...n ] ) ]
    [ ON { partition_scheme_name ( column_name ) | filegroup_name | DEFAULT } ]

-- 非聚集列存储
CREATE [ NONCLUSTERED ] [ ORDER ( ... ) ] COLUMNSTORE INDEX index_name
    ON table_name ( column_name [ ,...n ] )
    [ WHERE <filter_predicate> ]
    [ WITH ( <index_option> [ ,...n ] ) ]
    [ ON { partition_scheme_name ( column_name ) | filegroup_name | DEFAULT } ]
```

列存储可用选项：`DROP_EXISTING`、`MAXDOP`、`DATA_COMPRESSION`、`COMPRESSION_DELAY`、`ONLINE`（若干版本/版本限制）、`MEMORY_OPTIMIZED`（`BUCKET_COUNT`）。列存储索引不能有 `INCLUDE`、`ASC/DESC`（除 2022 有序列存储的 `ORDER`）、不能是唯一索引。

#### 5.4.4 XML 索引 / 空间索引 / 内存优化索引

```sql
CREATE [ PRIMARY ] XML INDEX index_name
    ON table_name ( xml_column_name )
    [ USING XML INDEX xml_index_name [ FOR { VALUE | PATH | PROPERTY } ] ]
    [ WITH ( <index_option> [ ,...n ] ) ]

CREATE SPATIAL INDEX index_name
    ON table_name ( spatial_column_name )
    [ USING GEOMETRY_GRID / GEOGRAPHY_GRID / GEOMETRY_AUTO_GRID / GEOGRAPHY_AUTO_GRID ]
    [ WITH ( <spatial_index_option> [ ,...n ] ) ]
    [ ON { filegroup_name | DEFAULT } ]

CREATE [ UNIQUE ] [ NONCLUSTERED ] [ HASH ] INDEX index_name
    ON memory_optimized_table ( column_name [ ,...n ] )
    WITH ( MEMORY_OPTIMIZED = ON [ , BUCKET_COUNT = n ] )
```

#### 5.4.5 ALTER INDEX / DROP INDEX

```sql
ALTER INDEX { index_name | ALL }
    ON <object>
    { REBUILD [ PARTITION = { ALL | partition_number } ]
        [ WITH ( <index_option> [ ,...n ] ) ]
    | REORGANIZE [ PARTITION = ... ] [ WITH ( LOB_COMPACTION = { ON | OFF } ) ]
    | DISABLE
    | ENABLE [ ( column_name ) ]
    | SET ( <index_option> [ ,...n ] )
    | RESUME
    | PAUSE
    | ABORT
    }

-- ALTER INDEX 额外选项：WAIT_AT_LOW_PRIORITY
WITH ( WAIT_AT_LOW_PRIORITY ( MAX_DURATION = minutes [ MINUTES ], ABORT_AFTER_WAIT = { NONE | SELF | BLOCKERS } ) )

DROP INDEX [ IF EXISTS ]
    { index_name ON <object> [ ,...n ] }
    [ WITH ( ONLINE = ON | OFF ) ]          -- 2016+ 在线删除
DROP INDEX table_or_view_name.index_name [ ,...n ]
```

- `ALTER INDEX ... REBUILD WITH (ONLINE = ON, MAXDOP = 2, DATA_COMPRESSION = PAGE)`。
- `ALTER INDEX` 参数中的 `WITH (...)` 与 `CREATE INDEX` 共用大部分 `<index_option>`，额外支持 `WAIT_AT_LOW_PRIORITY`、`LOB_COMPACTION` 等。

### 5.5 视图

```sql
CREATE [ OR ALTER ] VIEW [ schema_name . ] view_name [ ( column [ ,...n ] ) ]
    [ WITH { ENCRYPTION | SCHEMABINDING | VIEW_METADATA } [ ,...n ] ]
AS select_statement
[ WITH CHECK OPTION ]
[ ; ]

ALTER VIEW ...
DROP VIEW [ IF EXISTS ] view_name [ ,...n ]
```

- `SCHEMABINDING` 视图引用表必须带 schema；索引视图需 `WITH SCHEMABINDING` + 唯一聚集索引。
- `WITH CHECK OPTION` 限制通过视图修改的数据必须满足视图条件。

### 5.6 存储过程 / 函数

#### 5.6.1 存储过程

```sql
CREATE [ OR ALTER ] { PROC | PROCEDURE } [ schema_name . ] procedure_name
    [ ( { @parameter data_type } [ VARYING ] [ = default ] [ OUT | OUTPUT | READONLY ] ] [ ,...n ] ) ]
    [ WITH { ENCRYPTION | RECOMPILE | EXECUTE AS { CALLER | SELF | OWNER | 'user_name' } } [ ,...n ] ]
    [ FOR REPLICATION ]
AS { [ BEGIN ] sql_statement [ ; ] [ ...n ] [ END ] }
[ ; ]

ALTER { PROC | PROCEDURE } ...
DROP { PROC | PROCEDURE } [ IF EXISTS ] procedure_name [ ,...n ]

EXECUTE [ @return_status = ]
    { module_name [ ;number ] [ [ @parameter = ] { value | @variable [ OUTPUT ] | [ DEFAULT ] } ] [ ,...n ] }
    [ WITH { RECOMPILE | RESULT SETS ( ... ) } ]
```

- 过程内可以 `RETURN [code]`、`OUTPUT` 参数、`DECLARE`、`SET NOCOUNT ON`、临时表、游标、`BEGIN TRY...CATCH`。
- 动态 SQL：`EXEC(@sql)`、`EXEC sp_executesql @sql, N'@p INT', @p = 1`。
- 无参数调用可写 `EXEC dbo.Proc` 或 `EXEC dbo.Proc;`。

#### 5.6.2 函数

```sql
-- 标量函数
CREATE [ OR ALTER ] FUNCTION [ schema_name . ] fn_name
( [ @parameter [ AS ] data_type [ = default ] [ ,...n ] ] )
RETURNS data_type
[ WITH { SCHEMABINDING | ENCRYPTION | RETURNS NULL ON NULL INPUT | CALLED ON NULL INPUT
       | EXECUTE AS ... } [ ,...n ] ]
[ AS ]
BEGIN
    function_body
    RETURN scalar_expression
END

-- 内联表值函数（iTVF）
CREATE [ OR ALTER ] FUNCTION [ schema_name . ] fn_name
( [ @parameter [ AS ] data_type [ = default ] [ ,...n ] ] )
RETURNS TABLE
[ WITH { SCHEMABINDING | ENCRYPTION } ]
AS
RETURN ( select_statement )

-- 多语句表值函数（mTVF）
CREATE [ OR ALTER ] FUNCTION [ schema_name . ] fn_name
( [ @parameter [ AS ] data_type [ = default ] [ ,...n ] ] )
RETURNS @return_variable TABLE ( <table_type_definition> )
[ WITH { SCHEMABINDING | ENCRYPTION } ]
[ AS ]
BEGIN
    function_body
    RETURN
END

ALTER FUNCTION ... / DROP FUNCTION [ IF EXISTS ] fn_name [ ,...n ]
```

- 表值函数可在 `FROM`/`JOIN`/`APPLY` 中使用，必须带 schema：`SELECT * FROM dbo.fn_GetOrders(@id)`。
- 标量函数在表达式中使用：`dbo.fn_Calc(x)`；在 `WHERE` 中对列使用标量函数可能影响索引。

### 5.7 触发器

```sql
-- DML 触发器
CREATE [ OR ALTER ] TRIGGER [ schema_name . ] trigger_name
    ON { table | view }
    [ WITH { ENCRYPTION | EXECUTE AS { CALLER | SELF | OWNER | 'user_name' } } [ ,...n ] ]
    { FOR | AFTER | INSTEAD OF }
    { [ DELETE ] [ , ] [ INSERT ] [ , ] [ UPDATE ] }
    [ NOT FOR REPLICATION ]
AS
{ sql_statement [ ; ] [ ...n ] | EXTERNAL NAME ... }

-- DDL / LOGON 触发器
CREATE [ OR ALTER ] TRIGGER trigger_name
    ON { DATABASE | ALL SERVER }
    [ WITH { ENCRYPTION | EXECUTE AS ... } [ ,...n ] ]
    { FOR | AFTER } { event_type | event_group } [ ,...n ]
AS
{ sql_statement [ ; ] [ ...n ] }

CREATE TRIGGER trigger_name
    ON ALL SERVER [ WITH EXECUTE AS ... ]
    { FOR | AFTER } LOGON
AS { sql_statement [ ; ] [ ...n ] }

DROP TRIGGER [ IF EXISTS ] { trigger_name } [ ,...n ] [ ; ]
ALTER TRIGGER ...
```

- DML 触发器内可用 `inserted`、`deleted` 伪表，`UPDATE(col)` 函数，`IF EXISTS (SELECT ... FROM inserted)`。
- SQL Server 的 DML 触发器按语句触发（非 `FOR EACH ROW`）；不支持 MySQL 的 `BEFORE ... ON ... FOR EACH ROW` 语法，用 `AFTER`/`FOR`/`INSTEAD OF`。
- 禁用/启用：`DISABLE TRIGGER dbo.trg ON dbo.T` / `ENABLE TRIGGER ...`。

### 5.8 其它常用 DDL

```sql
CREATE SCHEMA schema_name [ AUTHORIZATION owner_name ] [ schema_element [ ...n ] ]
DROP SCHEMA [ IF EXISTS ] schema_name

CREATE USER user_name [ FOR LOGIN login_name ] [ WITH DEFAULT_SCHEMA = schema_name ]
CREATE ROLE role_name [ AUTHORIZATION owner_name ]
CREATE LOGIN login_name { WITH PASSWORD = 'password' [ MUST_CHANGE ] [ CHECK_POLICY = { ON | OFF } ... ] | FROM WINDOWS }

CREATE SEQUENCE [ schema_name . ] sequence_name
    [ AS data_type ] [ START WITH constant ] [ INCREMENT BY constant ]
    [ { MINVALUE | NO MINVALUE } ] [ { MAXVALUE | NO MAXVALUE } ]
    [ CYCLE | NO CYCLE ] [ CACHE [ constant ] | NO CACHE ]

CREATE SYNONYM [ schema_name . ] synonym_name FOR <object>
DROP SYNONYM [ IF EXISTS ] synonym_name

CREATE TYPE [ schema_name . ] type_name FROM data_type [ ( precision [ , scale ] ) ] [ NULL | NOT NULL ]
CREATE TYPE [ schema_name . ] type_name AS TABLE ( <table_definition> )
DROP TYPE [ IF EXISTS ] type_name

CREATE STATISTICS statistics_name ON table_or_view ( column [ ,...n ] )
    [ WHERE filter_predicate ] [ WITH { FULLSCAN | SAMPLE n PERCENT | ... } [ ,...n ] ]
UPDATE STATISTICS table_or_index_name [ ( index_name | ALL ) ]
    [ WITH [ FULLSCAN | SAMPLE n PERCENT | RESAMPLE ] [ ,...n ] ]
DROP STATISTICS table_or_view.statistics_name [ ,...n ]

CREATE PARTITION FUNCTION pf_name ( data_type ) AS RANGE { LEFT | RIGHT }
    FOR VALUES ( value [ ,...n ] )
CREATE PARTITION SCHEME ps_name AS PARTITION pf_name
    TO ( filegroup [ ,...n ] )
```

### 5.9 DCL

```sql
GRANT { ALL [ PRIVILEGES ] | permission [ ,...n ] }
    [ ON [ class :: ] securable ] TO principal [ ,...n ]
    [ WITH GRANT OPTION ] [ AS principal ]

DENY { ALL [ PRIVILEGES ] | permission [ ,...n ] }
    [ ON [ class :: ] securable ] TO principal [ ,...n ]
    [ CASCADE ] [ AS principal ]

REVOKE [ GRANT OPTION FOR ] { ALL [ PRIVILEGES ] | permission [ ,...n ] }
    [ ON [ class :: ] securable ] { FROM | TO } principal [ ,...n ]
    [ CASCADE ] [ AS principal ]
```

- 常见权限：`SELECT`、`INSERT`、`UPDATE`、`DELETE`、`REFERENCES`、`EXECUTE`、`ALTER`、`CONTROL`、`VIEW DEFINITION`、`TAKE OWNERSHIP`、`IMPERSONATE`、`CREATE TABLE`、`CREATE VIEW`、`CREATE PROCEDURE`、`CREATE FUNCTION`、`CREATE DATABASE`、`CONNECT`、`BACKUP DATABASE`、`BACKUP LOG`。
- `securable` 可为 `OBJECT::dbo.T`、`SCHEMA::dbo`、`DATABASE::db`、`SERVER::server`、`USER::user`、`ROLE::role` 等。
- 特殊：`GRANT ... ON SCHEMA::dbo TO role`；`DENY` 优先于 `GRANT`；`REVOKE ... CASCADE` 需配合 `GRANT ... WITH GRANT OPTION`。

### 5.10 TCL

```sql
BEGIN { TRAN | TRANSACTION } [ { transaction_name | @tran_name_variable }
    [ WITH MARK [ 'description' ] ] ]
BEGIN DISTRIBUTED { TRAN | TRANSACTION } [ transaction_name | @tran_name_variable ]
COMMIT { TRAN | TRANSACTION } [ transaction_name | @tran_name_variable ]
    [ WITH ( DELAYED_DURABILITY = { OFF | ON } ) ]
ROLLBACK { TRAN | TRANSACTION } [ transaction_name | @tran_name_variable | savepoint_name ]
SAVE { TRAN | TRANSACTION } savepoint_name
SET TRANSACTION ISOLATION LEVEL
    { READ UNCOMMITTED | READ COMMITTED | REPEATABLE READ | SNAPSHOT | SERIALIZABLE }
```

- 嵌套事务通过 `@@TRANCOUNT` 管理；`ROLLBACK` 回滚整个事务（除非到保存点）。
- SQL Server 默认自动提交；`SET IMPLICIT_TRANSACTIONS ON` 开启隐式事务。

---

## 6. 提示（Hints）与选项（Options）体系（重点）

MSSQL 里 `WITH` / `OPTION` 出现位置不同，含义完全不同：

| 出现位置 | 语法 | 含义 |
| --- | --- | --- |
| `WITH cte_name AS (...)` | 语句开头/子查询前 | 公共表表达式 CTE |
| `table_alias WITH (NOLOCK, ...)` | 表源或 DML 目标表后 | 表提示（table hint） |
| `OPTION (RECOMPILE, ...)` | 语句末尾（DML/SELECT/MERGE 的 `OPTION`） | 查询提示（query hint） |
| `CREATE INDEX ... WITH (ONLINE = ON, ...)` | 索引列/INCLUDE/WHERE 后 | 索引选项（index option） |
| `CREATE TABLE ... WITH (DATA_COMPRESSION = PAGE, ...)` | 表定义后 | 表选项（table option） |
| `ALTER TABLE ... WITH CHECK/NOCHECK` | `ALTER TABLE` 表名后 | 约束检查模式 |
| `MERGE ... WITH (HOLDLOCK)` | target 表后 | 表提示 |
| `CREATE PROCEDURE ... WITH RECOMPILE` | 过程名/参数后 | 过程选项 |
| `FOR XML ... WITH`（不存在） | — | 注意不是通用 WITH |

### 6.1 表提示（Table Hints）

语法：

```sql
FROM table_or_view [ [ AS ] alias ] [ WITH ( <table_hint> [ ,...n ] ) ]

<table_hint> ::=
    KEEPIDENTITY
  | KEEPDEFAULTS
  | IGNORE_CONSTRAINTS
  | IGNORE_TRIGGERS
  | NOEXPAND
  | INDEX ( index_value [ ,...n ] ) | INDEX = index_value
  | FORCESEEK [ ( index_name ( index_column_name [ ,...n ] ) ) ]
  | FORCESCAN
  | HOLDLOCK
  | NOLOCK
  | PAGLOCK
  | READCOMMITTED
  | READCOMMITTEDLOCK
  | READPAST
  | READUNCOMMITTED
  | REPEATABLEREAD
  | ROWLOCK
  | SERIALIZABLE
  | SNAPSHOT
  | SPATIAL_WINDOW_MAX_CELLS = integer
  | TABLOCK
  | TABLOCKX
  | UPDLOCK
  | XLOCK
```

| 提示 | 语法/参数 | 说明 |
| --- | --- | --- |
| `NOLOCK` | 无 | 等价 `READUNCOMMITTED`；不申请共享锁，可脏读、不可重复读、幻读；只读查询常用 |
| `READUNCOMMITTED` | 无 | 允许脏读 |
| `READCOMMITTED` | 无 | 使用提交读隔离（已是默认；不同版本行为差异） |
| `READCOMMITTEDLOCK` | 无 | 提交读并获取共享锁，不读取行版本 |
| `REPEATABLEREAD` | 无 | 可重复读隔离 |
| `SERIALIZABLE` | 无 | 可串行化隔离 |
| `SNAPSHOT` | 无 | 行版本快照读（数据库需 `ALLOW_SNAPSHOT_ISOLATION ON`） |
| `HOLDLOCK` | 无 | 等价 `SERIALIZABLE`，锁持有到事务结束 |
| `UPDLOCK` | 无 | 读取时持更新锁到事务结束，防并发更新 |
| `XLOCK` | 无 | 持有排他锁到事务结束 |
| `ROWLOCK` | 无 | 行级锁 |
| `PAGLOCK` | 无 | 页级锁 |
| `TABLOCK` | 无 | 表级共享锁 |
| `TABLOCKX` | 无 | 表级排他锁 |
| `READPAST` | 无 | 跳过已锁定行（读已提交/可重复读/可串行化下有效） |
| `NOEXPAND` | 无 | 索引视图不展开为基础表（查询优化器直接使用索引视图索引） |
| `INDEX` | `( index_value [ ,...n ] )` 或 `= index_value` | 指定索引；`index_value` 为索引名；`INDEX(0)` 强制表扫描（旧写法） |
| `FORCESEEK` | 可带 `( index_name ( index_column_name [ ,...n ] ) )` | 强制索引查找；可与列列表指定查找列 |
| `FORCESCAN` | 无 | 强制索引扫描 |
| `KEEPIDENTITY` | 无 | `INSERT ... SELECT`/`BULK INSERT` 时保留源 `IDENTITY` 值 |
| `KEEPDEFAULTS` | 无 | 批量导入时保留列默认值 |
| `IGNORE_CONSTRAINTS` | 无 | 批量导入忽略约束检查 |
| `IGNORE_TRIGGERS` | 无 | 批量导入忽略触发器 |
| `SPATIAL_WINDOW_MAX_CELLS` | `= integer` | 空间索引查询窗口最大单元格数（1–8192） |

注意：

- 表提示 `WITH (...)` 紧跟在表/别名后，**不是** `WHERE` 后；例如 `SELECT * FROM dbo.Users u WITH (NOLOCK, INDEX(IX_Users_Email)) WHERE u.id = 1`。
- `INSERT`/`UPDATE`/`DELETE`/`MERGE` 的目标表后同样是表提示语法：`UPDATE dbo.Users WITH (ROWLOCK) SET ...`。
- `WITH (NOLOCK)` 不能与 `READCOMMITTEDLOCK`、`SNAPSHOT` 等冲突提示混用；`KEEPIDENTITY`/`KEEPDEFAULTS`/`IGNORE_CONSTRAINTS`/`IGNORE_TRIGGERS` 仅特定批量导入/INSERT 场景有效。
- MSSQL 没有 `NOWAIT` 表提示（不要把它当作 T-SQL 表提示）。

### 6.2 查询提示（Query Hints，OPTION 子句）

语法：

```sql
[ OPTION ( <query_hint> [ ,...n ] ) ]

<query_hint> ::= {
    { HASH | ORDER } GROUP
  | { CONCAT | HASH | MERGE } UNION
  | { LOOP | MERGE | HASH } JOIN
  | EXPAND VIEWS
  | FAST number_rows
  | FORCE ORDER
  | IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX
  | KEEP PLAN
  | KEEPFIXED PLAN
  | MAXDOP number_of_processors
  | MAXRECURSION number
  | OPTIMIZE FOR ( @variable_name { UNKNOWN | = literal_constant } [ ,...n ] )
  | OPTIMIZE FOR UNKNOWN
  | PARAMETERIZATION { SIMPLE | FORCED }
  | RECOMPILE
  | ROBUST PLAN
  | USE PLAN N'xml_plan'
  | USE HINT ( 'hint_name' [ ,...n ] )
  | QUERYTRACEON number
  | DISABLE_OPTIMIZER_ROWGOAL
  | ENABLE_QUERY_OPTIMIZER_HOTFIXES
  | NO_PERFORMANCE_SPOOL
  | LABEL = 'label'
  | DISABLE_BATCH_MODE_ADAPTIVE_JOINS
}
```

| 提示 | 语法 | 说明 |
| --- | --- | --- |
| `{ HASH \| ORDER } GROUP` | `HASH GROUP` / `ORDER GROUP` | 分组/聚合使用哈希或排序 |
| `{ CONCAT \| HASH \| MERGE } UNION` | 三选一 | 集合运算连接策略 |
| `{ LOOP \| MERGE \| HASH } JOIN` | 三选一 | 连接策略 |
| `EXPAND VIEWS` | 无 | 展开索引视图（禁用索引视图优化） |
| `FAST number_rows` | `FAST 10` | 优化快速返回前 n 行 |
| `FORCE ORDER` | 无 | 保持查询中 FROM 的连接顺序 |
| `IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX` | 无 | 忽略非聚集列存储索引 |
| `KEEP PLAN` | 无 | 统计更新时减少重编译 |
| `KEEPFIXED PLAN` | 无 | 统计更新时不重编译 |
| `MAXDOP number` | `MAXDOP 4` | 查询级最大并行度；`0` 使用服务器设置，`1` 禁用并行 |
| `MAXRECURSION number` | `MAXRECURSION 0..32767` | CTE 最大递归次数，`0` 不限 |
| `OPTIMIZE FOR (@var { = value \| UNKNOWN })` | `OPTIMIZE FOR (@id = 1)` | 按指定参数值/未知优化 |
| `OPTIMIZE FOR UNKNOWN` | 无 | 按平均选择性优化 |
| `PARAMETERIZATION { SIMPLE \| FORCED }` | 二选一 | 参数化行为 |
| `RECOMPILE` | 无 | 每次执行重新编译，不缓存计划 |
| `ROBUST PLAN` | 无 | 强制生成最坏行宽计划 |
| `USE PLAN N'xml_plan'` | 无 | 强制使用指定 XML 计划 |
| `USE HINT ('hint_name' [,...])` | 如 `USE HINT('FORCE_LEGACY_CARDINALITY_ESTIMATION')` | 启用指定查询优化器提示 |
| `QUERYTRACEON number` | `QUERYTRACEON 9481` | 启用跟踪标志（需 sysadmin） |
| `DISABLE_OPTIMIZER_ROWGOAL` | 无 | 禁用行目标优化 |
| `ENABLE_QUERY_OPTIMIZER_HOTFIXES` | 无 | 启用查询优化器热修复 |
| `NO_PERFORMANCE_SPOOL` | 无 | 禁用性能 spool |
| `LABEL = 'label'` | `LABEL = 'report'` | 查询标签（Extended Events 可见） |
| `DISABLE_BATCH_MODE_ADAPTIVE_JOINS` | 无 | 禁用批处理模式自适应连接 |

常见 `USE HINT` 名称：

- `FORCE_LEGACY_CARDINALITY_ESTIMATION`
- `ENABLE_HIST_AMENDMENT_FOR_ASC_KEYS`
- `ASSUME_MIN_SELECTIVITY_FOR_FILTER_ESTIMATES`
- `ASSUME_FULL_SELECTIVITY_FOR_FILTER_ESTIMATES`
- `FORCE_DEFAULT_CARDINALITY_ESTIMATION`
- `USE_CURRENT_CARDINALITY_ESTIMATION`
- `DISABLE_OPTIMIZED_PLAN_FORCING`
- `DISABLE_PARAMETER_SNIFFING`
- `DISABLE_BATCH_MODE_ADAPTIVE_JOINS`
- `DISABLE_BATCH_MODE_ON_MEMORY_OPTIMIZED_TABLES`
- `DISABLE_DEFERRED_COMPILATION_TV`
- `DISABLE_INTERLEAVED_EXECUTION_TVF`
- `QUERY_OPTIMIZER_HOTFIXES`

`OPTION (...)` 位置：只出现在语句末尾（`ORDER BY` / `FOR XML` / `FOR JSON` 之后，`MERGE` 可在 `OUTPUT` 之后），多个提示逗号分隔，例如：

```sql
SELECT * FROM dbo.Users u WITH (NOLOCK)
ORDER BY u.Id OFFSET 0 ROWS FETCH NEXT 50 ROWS ONLY
OPTION (RECOMPILE, MAXDOP 2, OPTIMIZE FOR (@id = 1), USE HINT('DISABLE_PARAMETER_SNIFFING'));
```

### 6.3 JOIN 提示 / 表值函数提示

- 旧式 JOIN 提示：`SELECT ... FROM a INNER LOOP JOIN b ON ...` / `MERGE JOIN` / `HASH JOIN` / `REMOTE JOIN`（位于 `JOIN` 左侧，现代代码更常用 `OPTION (LOOP JOIN)`）。
- `FORCE ORDER`、`KEEP PLAN` 等也可通过 `OPTION`。
- 表值函数无独立提示，使用表提示/查询提示。

### 6.4 其它 `WITH` 选项（不要与表提示混淆）

- `ALTER TABLE t WITH CHECK ADD CONSTRAINT ...` / `WITH NOCHECK ADD ...`；`ALTER TABLE t CHECK CONSTRAINT ALL`。
- `ALTER TABLE t SET (SYSTEM_VERSIONING = ON (HISTORY_TABLE = dbo.THistory, DATA_CONSISTENCY_CHECK = ON))`。
- `CREATE TABLE t (...) WITH (DATA_COMPRESSION = PAGE, ...)`。
- `CREATE INDEX ... WITH (ONLINE = ON, ...)`（详见 5.4.2）。
- `CREATE PROCEDURE p WITH RECOMPILE AS ...`、`CREATE VIEW v WITH SCHEMABINDING AS ...`、`CREATE TRIGGER tr ON t WITH ENCRYPTION AFTER INSERT AS ...`。
- `EXEC p @x = 1 WITH RECOMPILE`、`EXEC p WITH RESULT SETS (...)`。
- `MERGE ... WITH (HOLDLOCK)` 是表提示而非 CTE。
- `BULK INSERT t FROM 'file' WITH (FIELDTERMINATOR = ',', ROWTERMINATOR = '\n', FIRSTROW = 2, TABLOCK, CHECK_CONSTRAINTS)`：`BULK INSERT` 的 `WITH (...)` 是批量导入选项列表（见 6.5）。

### 6.5 BULK INSERT / OPENROWSET 的 WITH 选项（常用）

`BULK INSERT ... WITH (...)` / `OPENROWSET(BULK ...) WITH (...)`：

`FORMAT`、`DATAFILETYPE`、`FIELDTERMINATOR`、`ROWTERMINATOR`、`FIRSTROW`、`LASTROW`、`MAXERRORS`、`ERRORFILE`、`BATCHSIZE`、`CHECK_CONSTRAINTS`、`FIRE_TRIGGERS`、`KEEP_NULLS`、`KEEPIDENTITY`、`KEEPDEFAULTS`、`TABLOCK`、`ORDER (...)`、`ROWS_PER_BATCH`、`CODEPAGE`、`FIELDQUOTE`、`UNEXPECTED_DATA` 等。

### 6.6 DBCC 选项

```sql
DBCC <command> [ ( arg [ ,...n ] ) ] [ WITH <dbcc_option> [ ,...n ] ]
```

常用命令：`CHECKDB`、`CHECKTABLE`、`CHECKALLOC`、`CHECKCATALOG`、`CHECKCONSTRAINTS`、`CHECKFILEGROUP`、`CHECKIDENT`、`DBREINDEX`、`INDEXDEFRAG`、`SHRINKDATABASE`、`SHRINKFILE`、`FREEPROCCACHE`、`DROPCLEANBUFFERS`、`INPUTBUFFER`、`OUTPUTBUFFER`、`SQLPERF`、`TRACEON`、`TRACEOFF`、`USEROPTIONS`、`UPDATEUSAGE`、`SHOW_STATISTICS`、`SHOWCONTIG`。

常用 `WITH` 选项：`ALL_ERRORMSGS`、`DATA_PURITY`、`ESTIMATEONLY`、`EXTENDED_LOGICAL_CHECKS`、`HISTOGRAM`、`MAXDOP = n`、`NO_INFOMSGS`、`NOINDEX`、`PHYSICAL_ONLY`、`STAT_IO`、`STAT_TIME`、`TABLERESULT`、`TABLERESULTS`。

---

## 7. 会话 `SET` 选项

| 语法 | 常用值 | 说明 |
| --- | --- | --- |
| `SET NOCOUNT { ON \| OFF }` | ON/OFF | 不返回受影响行数消息（存储过程常用） |
| `SET XACT_ABORT { ON \| OFF }` | ON/OFF | 运行时错误自动回滚整个事务 |
| `SET ANSI_NULLS { ON \| OFF }` | ON/OFF | `= NULL` 比较语义 |
| `SET QUOTED_IDENTIFIER { ON \| OFF }` | ON/OFF | 双引号作为标识符 |
| `SET ANSI_PADDING / ANSI_WARNINGS / ARITHABORT / CONCAT_NULL_YIELDS_NULL / NUMERIC_ROUNDABORT { ON \| OFF }` | ON/OFF | 兼容性/计算列索引相关 |
| `SET DATEFORMAT { mdy \| dmy \| ymd \| ydm \| myd \| dym }` | 格式 | 日期解析顺序 |
| `SET DATEFIRST n` | 1–7 | 周起始日 |
| `SET LANGUAGE language_name` | `us_english` 等 | 消息/日期语言 |
| `SET LOCK_TIMEOUT ms` | 整数毫秒 | 锁等待超时（-1 无限） |
| `SET DEADLOCK_PRIORITY { LOW \| NORMAL \| HIGH \| -10..10 }` | — | 死锁牺牲优先级 |
| `SET TRANSACTION ISOLATION LEVEL ...` | 见 TCL | 隔离级别 |
| `SET STATISTICS { IO \| TIME \| XML \| PROFILE } { ON \| OFF }` | ON/OFF | 统计信息输出 |
| `SET SHOWPLAN_ALL / SHOWPLAN_TEXT / SHOWPLAN_XML { ON \| OFF }` | ON/OFF | 返回估计计划而非执行 |
| `SET FMTONLY { ON \| OFF }` | ON/OFF | 只返回元数据（已弃用） |
| `SET IDENTITY_INSERT [schema.]table { ON \| OFF }` | ON/OFF | 允许显式插入 `IDENTITY` 值（一次一表） |
| `SET ROWCOUNT n` | 0/整数 | 限制返回/影响行数 |
| `SET IMPLICIT_TRANSACTIONS { ON \| OFF }` | ON/OFF | 隐式开启事务 |
| `SET CONTEXT_INFO 0x...` | 二进制 | 会话上下文（最多 128 字节） |
| `SET @variable = expression` | — | 变量赋值 |
| `SET @cursor = CURSOR ... FOR select` | — | 游标声明（旧式） |

---

## 8. 变量、控制流、游标、错误处理

```sql
-- 变量
DECLARE @i INT = 0, @name NVARCHAR(50) = N'';
DECLARE @t TABLE (id INT PRIMARY KEY, name NVARCHAR(50));
DECLARE @cur CURSOR;
SET @cur = CURSOR LOCAL FAST_FORWARD FOR SELECT id FROM dbo.T;
OPEN @cur;
FETCH NEXT FROM @cur INTO @i;
WHILE @@FETCH_STATUS = 0
BEGIN
    -- ...
    FETCH NEXT FROM @cur INTO @i;
END
CLOSE @cur;
DEALLOCATE @cur;

-- 控制流
IF @i > 0
    PRINT N'positive';
ELSE IF @i = 0
    PRINT N'zero';
ELSE
    PRINT N'negative';

WHILE @i < 10
BEGIN
    SET @i += 1;
    IF @i = 5 CONTINUE;
    IF @i = 8 BREAK;
END

BEGIN TRY
    -- ...
    THROW 50001, N'custom error', 1;
END TRY
BEGIN CATCH
    DECLARE @msg NVARCHAR(4000) = ERROR_MESSAGE();
    DECLARE @num INT = ERROR_NUMBER();
    RAISERROR(N'Error %d: %s', 16, 1, @num, @msg);
END CATCH

WAITFOR DELAY '00:00:05';
WAITFOR TIME '23:00:00';

-- EXEC / 动态 SQL
EXEC dbo.usp_UpdateUser @UserId = 1, @Name = N'Alice';
EXEC sp_executesql N'SELECT * FROM dbo.T WHERE id = @id', N'@id INT', @id = 1;
```

- `GO` 仅批处理分隔符；`CREATE VIEW/PROCEDURE/FUNCTION/TRIGGER` 须是批处理首条语句（`CREATE OR ALTER` 同样要求）。
- `USE db` 切换数据库上下文。
- 局部变量作用域为批处理/存储过程；表变量不参与统计信息（无统计直方图），不跨批处理。

---

## 9. 备份恢复与其它管理语句

```sql
BACKUP DATABASE database_name
    TO DISK = 'path.bak'
    [ WITH { INIT | NOINIT | FORMAT | COPY_ONLY | COMPRESSION | CHECKSUM
           | STATS [ = percentage ] | NAME = 'backup name' | DESCRIPTION = '...' } [ ,...n ] ]

RESTORE DATABASE database_name
    FROM DISK = 'path.bak'
    [ WITH { NORECOVERY | RECOVERY | REPLACE | MOVE 'logical' TO 'physical' | FILE = n
           | STATS [ = percentage ] } [ ,...n ] ]

BACKUP LOG database_name TO DISK = 'path.trn' [ WITH ... ]
RESTORE LOG database_name FROM DISK = 'path.trn' [ WITH NORECOVERY | RECOVERY | STOPAT ... ]

CHECKPOINT [ checkpoint_duration ]
KILL session_id [ WITH STATUSONLY ]
SHUTDOWN [ WITH NOWAIT ]
RECONFIGURE [ WITH OVERRIDE ]
```

---

## 10. 对象搜索/定义查询中会遇到的系统视图与函数

- 系统目录：`sys.objects`、`sys.tables`、`sys.views`、`sys.columns`、`sys.indexes`、`sys.index_columns`、`sys.foreign_keys`、`sys.foreign_key_columns`、`sys.check_constraints`、`sys.default_constraints`、`sys.triggers`、`sys.sql_modules`、`sys.schemas`、`sys.databases`、`sys.procedures`、`sys.parameters`、`sys.types`、`sys.dm_exec_requests`、`sys.dm_exec_sessions`、`sys.dm_tran_locks`、`sys.dm_db_partition_stats`、`sys.dm_exec_query_stats`、`sys.all_objects`、`sys.system_objects`。
- 元数据函数：`OBJECT_ID()`、`OBJECT_NAME()`、`OBJECT_DEFINITION()`、`OBJECT_SCHEMA_NAME()`、`COL_NAME()`、`COL_LENGTH()`、`TYPE_NAME()`、`SCHEMA_ID()`、`DB_ID()`、`DB_NAME()`、`SERVERPROPERTY()`、`DATABASEPROPERTYEX()`、`HAS_PERMS_BY_NAME()`、`ISNUMERIC()`、`ISJSON()`、`JSON_VALUE()`、`JSON_QUERY()`、`JSON_MODIFY()`、`OPENJSON()`。
- 常用系统存储过程：`sp_executesql`、`sp_help`、`sp_helpdb`、`sp_who`、`sp_who2`、`sp_lock`、`sp_spaceused`、`sp_rename`、`sp_configure`、`sp_updatestats`、`sp_refreshview`、`sp_refreshsqlmodule`、`sp_describe_first_result_set`。

---

## 11. 语法易错点与方言差异

| 项目 | MSSQL 正确写法 | 常见误写/别方言 |
| --- | --- | --- |
| 调用存储过程 | `EXEC dbo.p @a = 1` / `EXECUTE ...` | `CALL dbo.p(1)`（MySQL/MariaDB） |
| 分页 | `ORDER BY ... OFFSET n ROWS FETCH NEXT m ROWS ONLY` / `TOP (m)` | `LIMIT n, m`（MySQL/SQLite） |
| 自增列 | `IDENTITY(1,1)` | `AUTO_INCREMENT`（MySQL）/ `AUTOINCREMENT`（SQLite） |
| 替换插入 | `MERGE` / `UPDATE ... IF @@ROWCOUNT = 0 INSERT` | `REPLACE INTO` / `ON DUPLICATE KEY UPDATE`（MySQL）/ `ON CONFLICT`（SQLite） |
| 表提示 | `FROM t WITH (NOLOCK)` / `UPDATE t WITH (ROWLOCK) SET ...` | `FROM t NOLOCK`（无 WITH）、`NOWAIT`（不是 T-SQL 表提示） |
| 查询提示 | `OPTION (RECOMPILE, MAXDOP 2)` 位于语句末尾 | 放在 WHERE 前、或在 `SELECT` 后 |
| 建索引 | `CREATE INDEX idx ON dbo.T (col) WITH (ONLINE = ON)` | 把 `WITH (...)` 放在 `ON` 表名之前或把索引选项当查询提示 |
| 改表 | `ALTER TABLE dbo.T ADD Col INT` / `ALTER COLUMN` | `ALTER TABLE ... MODIFY COLUMN`（MySQL） |
| 删除索引 | `DROP INDEX idx ON dbo.T` | `DROP INDEX idx`（MySQL 用 `ON table` 可选；SQL Server 必须 `ON object`） |
| 建库 | `CREATE DATABASE db ON PRIMARY (...)` | `CREATE SCHEMA` 当数据库（SQL Server schema 是数据库内命名空间） |
| 触发器 | `CREATE TRIGGER tr ON dbo.T AFTER INSERT AS ...` | `CREATE TRIGGER tr BEFORE INSERT ON T FOR EACH ROW`（MySQL） |
| 视图 | `CREATE OR ALTER VIEW v AS SELECT ...` | `CREATE OR REPLACE VIEW`（MySQL/SQLite） |
| 存储过程 | `CREATE OR ALTER PROCEDURE p AS ...` | `CREATE OR REPLACE PROCEDURE` |
| 返回结果集 | `SELECT` / `OUTPUT INSERTED.*` | `RETURNING *`（SQLite/MariaDB） |
| 控制台命令 | `GO` 仅工具识别，不能 SQL 内嵌 | 把 `GO` 当语句提交 |
| 字符串拼接 | `+` / `CONCAT()`；`CONCAT_NULL_YIELDS_NULL` 影响 `+` | `\|\|`（需 `CONCAT_NULL_YIELDS_NULL OFF`? 非标准） |
| 标识符引用 | `[name]` / `"name"`（QUOTED_IDENTIFIER ON） | 反引号 `` `name` ``（MySQL/SQLite） |
| 临时表 | `#tmp`、`##global` | `CREATE TEMPORARY TABLE`（MySQL/SQLite） |
| 注释 | `--`、`/* */`（可嵌套） | `#` 不是 MSSQL 注释 |

---

## 12. 参考来源

- Microsoft Learn — Transact-SQL 参考：`SELECT`、`WITH common_table_expression`、`FROM`、`Table Hints (Transact-SQL)`、`Query Hints (Transact-SQL)`、`CREATE INDEX (Transact-SQL)`、`ALTER INDEX (Transact-SQL)`、`DROP INDEX (Transact-SQL)`、`CREATE TABLE (Transact-SQL)`、`ALTER TABLE (Transact-SQL)`、`CREATE PROCEDURE (Transact-SQL)`、`CREATE FUNCTION (Transact-SQL)`、`CREATE TRIGGER (Transact-SQL)`、`MERGE (Transact-SQL)`、`INSERT (Transact-SQL)`、`UPDATE (Transact-SQL)`、`DELETE (Transact-SQL)`、`SET Statements`、`DBCC (Transact-SQL)`、`GRANT (Transact-SQL)`、`Transaction Statements`。
- 说明：语法块为常用语法摘要，未列出所有已弃用参数与边缘版本选项；涉及版本/版本功能（`RESUMABLE`、`OPTIMIZE_FOR_SEQUENTIAL_KEY`、有序列存储、`ONLINE` 支持范围等）以目标 SQL Server 版本官方文档为准。
