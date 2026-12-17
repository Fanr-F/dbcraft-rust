# MySQL 语法整理

> 目的：整理 MySQL / MariaDB 的语法参考（词法、查询、DML、DDL、提示、事务、管理语句与函数）。
> 范围：以 MySQL 8.0/8.4 官方 Reference Manual 为主，末尾单列 MariaDB 差异（DBCraft 同时支持 `MySql` 与 `MariaDb` 方言）；默认 `sql_mode` 为 MySQL 8 默认值，必要时指出 `ONLY_FULL_GROUP_BY`、`ANSI_QUOTES`、`NO_BACKSLASH_ESCAPES` 等影响。
> 约定：`{ A | B }` 必选其一，`[ ]` 可选，`[,...n]` 为逗号重复；关键字大小写不敏感；标识符大小写取决于 `lower_case_table_names`（Linux 默认 0 区分，Windows 默认 1 不区分）。

---

## 1. 词法与标识符

### 1.1 标识符

| 形式 | 示例 | 说明 |
| --- | --- | --- |
| 常规标识符 | `users`、`order_items`、`t1` | 可含字母、数字、`_`、`$`、Unicode；不能以数字结尾（未加引号时） |
| 反引号引用 | `` `order details` ``、`` `a``b` `` | 可含任意字符；`` ` `` 转义为 ```` `` ```` |
| 双引号引用 | `"order details"` | 仅 `ANSI_QUOTES` 模式下作为标识符；默认是字符串字面量 |
| 表别名/列别名 | `FROM users u`、`AS total_count` | 别名可带引号；`AS` 可省略（列别名建议保留 `AS`） |
| 用户变量 | `@id`、`@total := 0` | 会话级；`SET @x = ...` 或 `SELECT @x := ...` |
| 系统变量 | `@@version`、`@@session.sql_mode`、`@@global.max_connections` | 可带 `SESSION`/`GLOBAL` 作用域 |
| 数据库限定名 | `db.users`、`db`.`users` | MySQL 中 database 与 schema 等价（无独立 schema 概念） |
| 临时表 | `CREATE TEMPORARY TABLE tmp (...)` | 没有 `#tmp` 前缀；`#` 是 MySQL 行注释符 |
| 保留字 | `SELECT`、`ORDER`、`GROUP`… | 作为标识符必须用反引号引用 |

### 1.2 字面量、注释、分隔符

- 字符串：`'text'`、`"text"`（默认模式下为字符串）、`N'text'`、`_utf8mb4'text'`、`X'1F'`/`0x1F`、`B'1010'`/`0b1010`；单引号转义 `''` 或 `\'`（受 `NO_BACKSLASH_ESCAPES` 影响）、`"` 转义同理。
- 数字：整数、小数、科学计数 `1e3`；支持下划线分隔（8.0.16+，如 `1_000_000`）。
- 布尔：`TRUE`/`FALSE` 等价 `1`/`0`。
- 日期时间：`'2026-01-01'`、`'2026-01-01 12:34:56'`、`TIMESTAMP '...'`、`DATE '...'`、`TIME '...'`（标准字面量）。
- 注释：
  - `-- ` 或 `--\t` / `--\n`（`--` 后必须有空白/控制字符）；
  - `#` 到行尾；
  - `/* 普通多行 */`（MySQL 不嵌套）；
  - `/*! MySQL 可执行注释 */`、`/*!80000 ... */`（版本条件执行；不是普通注释）；
  - `/*+ optimizer_hint */`（优化器提示，见 6.2，**不能**当普通注释忽略）。
- `DELIMITER` 是 mysql 客户端命令，用于存储过程/触发器/函数体中含 `;` 的场景（`DELIMITER $$` ... `DELIMITER ;`）；服务器本身不识别 `DELIMITER`，脚本工具/编辑器执行时需处理。

### 1.3 数据类型

| 类别 | 类型 |
| --- | --- |
| 整数 | `TINYINT`、`SMALLINT`、`MEDIUMINT`、`INT`/`INTEGER`、`BIGINT`、`BOOL`/`BOOLEAN`（`TINYINT(1)` 别名）、`SERIAL`（`BIGINT UNSIGNED NOT NULL AUTO_INCREMENT UNIQUE` 别名） |
| 定点 | `DECIMAL(M,D)`/`DEC`/`NUMERIC`/`FIXED` |
| 浮点 | `FLOAT(p)`、`FLOAT(M,D)`、`DOUBLE [PRECISION]`、`REAL`（默认 `DOUBLE`，`REAL_AS_FLOAT` 下为 `FLOAT`） |
| 位 | `BIT(M)`（1–64，默认 1） |
| 日期时间 | `DATE`、`DATETIME[(fsp)]`、`TIMESTAMP[(fsp)]`、`TIME[(fsp)]`、`YEAR[(4)]` |
| 字符串 | `CHAR[(M)]`、`VARCHAR(M)`、`BINARY[(M)]`、`VARBINARY(M)`、`TINYBLOB`、`BLOB[(M)]`、`MEDIUMBLOB`、`LONGBLOB`、`TINYTEXT`、`TEXT[(M)]`、`MEDIUMTEXT`、`LONGTEXT`、`ENUM('a','b',...)`、`SET('a','b',...)` |
| JSON | `JSON`（8.0.17+ 支持在 `INSERT` 中使用 `JSON_ARRAY()`/`JSON_OBJECT()` 等） |
| 空间 | `GEOMETRY`、`POINT`、`LINESTRING`、`POLYGON`、`MULTIPOINT`、`MULTILINESTRING`、`MULTIPOLYGON`、`GEOMETRYCOLLECTION` |
| 其它 | `VECTOR`（9.x 新增，8.x 无） |

数值类型可带 `SIGNED`/`UNSIGNED`、`ZEROFILL`（慎用）；整数显示宽度 `INT(11)` 在 8.0.17+ 已弃用；字符类型可带 `CHARACTER SET cs`、`COLLATE coll`。

---

## 2. 语句总览

| 类别 | 语句 |
| --- | --- |
| 查询 | `SELECT`、`WITH` CTE、`TABLE`、`VALUES`、`UNION`、窗口函数、`SELECT ... INTO`、`FOR UPDATE`/`FOR SHARE`、`LATERAL` 派生表、`JSON_TABLE` |
| DML | `INSERT`（含 `IGNORE`、`ON DUPLICATE KEY UPDATE`、`INSERT ... SELECT`、`INSERT ... SET`）、`REPLACE`、`UPDATE`（单表/多表）、`DELETE`（单表/多表）、`LOAD DATA`、`LOAD XML`、`DO`、`CALL` |
| DDL | `CREATE`/`ALTER`/`DROP` + `DATABASE`/`SCHEMA`、`TABLE`、`INDEX`、`VIEW`、`PROCEDURE`、`FUNCTION`、`TRIGGER`、`EVENT`、`USER`、`ROLE`、`TABLESPACE`、`SPATIAL REFERENCE SYSTEM`、`SERVER`、`LOGFILE GROUP` |
| 权限 | `GRANT`、`REVOKE`、`CREATE USER`、`ALTER USER`、`DROP USER`、`RENAME USER`、`SET PASSWORD`、`SET ROLE`、`FLUSH PRIVILEGES` |
| 事务/锁 | `START TRANSACTION`、`BEGIN`、`COMMIT`、`ROLLBACK`、`SAVEPOINT`、`RELEASE SAVEPOINT`、`LOCK TABLES`、`UNLOCK TABLES`、`SET TRANSACTION`、`XA ...` |
| 会话/管理 | `USE`、`SET`、`SHOW`、`DESCRIBE`/`EXPLAIN`、`ANALYZE TABLE`、`CHECK TABLE`、`CHECKSUM TABLE`、`OPTIMIZE TABLE`、`REPAIR TABLE`、`FLUSH`、`KILL`、`RESET`、`PURGE`、`CHANGE REPLICATION SOURCE TO`、`START/STOP REPLICA`、`RESET PERSIST` |
| 存储程序 | 存储过程、函数、触发器、事件体内部的 `BEGIN...END`、`DECLARE`、游标、`HANDLER`、条件语句、循环、`SIGNAL`/`RESIGNAL` |
| 其它 | `HELP`、`INSTALL PLUGIN`、`UNINSTALL PLUGIN`、`RESTART`、`SHUTDOWN`、`IMPORT TABLE`、`CLONE` |

---

## 3. 查询（SELECT）

### 3.1 完整语法骨架

```sql
[ WITH [ RECURSIVE ]
    cte_name [ ( column_name [ ,...n ] ) ] AS ( subquery ) [ ,...n ] ]
SELECT
    [ ALL | DISTINCT | DISTINCTROW ]
    [ HIGH_PRIORITY ]
    [ STRAIGHT_JOIN ]
    [ SQL_SMALL_RESULT ] [ SQL_BIG_RESULT ] [ SQL_BUFFER_RESULT ]
    [ SQL_NO_CACHE ] [ SQL_CALC_FOUND_ROWS ]
    select_expr [ [ AS ] alias ] [ ,...n ]
    [ INTO { OUTFILE 'file' [ CHARACTER SET charset ] [ FIELDS ... ] [ LINES ... ]
           | DUMPFILE 'file'
           | @var_name [ ,...n ] } ]
    [ FROM table_references
        [ PARTITION ( partition_names ) ]
        [ index_hint [ ,...n ] ]
        [ WHERE where_condition ]
        [ GROUP BY { col_name | expr | position }
            [ ASC | DESC ] [ ,...n ]
            [ WITH ROLLUP ]
        [ HAVING where_condition ]
        [ WINDOW window_name AS ( window_spec ) [ ,...n ] ]
        [ ORDER BY { col_name | expr | position }
            [ ASC | DESC ] [ ,...n ]
        [ LIMIT { [ offset , ] row_count | row_count OFFSET offset } ]
        [ PROCEDURE ANALYSE ( [ arg_list ] ) ]
        [ INTO @var_name [ ,...n ] ]
        [ FOR { UPDATE | SHARE }
            [ OF table_name [ ,...n ] ]
            [ NOWAIT | SKIP LOCKED ]
        | LOCK IN SHARE MODE ]
    ]
[ UNION [ ALL | DISTINCT ] select_statement ... ]
[ ORDER BY ... ]
[ LIMIT ... ]
[ INTO OUTFILE ... ]
```

说明：

- `WITH` 是 CTE；**MySQL 没有 MSSQL 那种 `WITH (NOLOCK)` 表提示**（`WITH` 后只能跟 CTE 名或 `ROLLUP`/`CHECK OPTION`/`PARSER` 等固定位置）。
- `SELECT ... INTO @var` 可放在 `FROM` 前或语句末尾；`INTO OUTFILE` 只能写文件（服务端路径，需 `FILE` 权限）。
- 8.0.19+ 支持 `TABLE tbl ORDER BY ... LIMIT ...`、`VALUES ROW(1,2), ROW(3,4)` 作为查询语句。
- `LIMIT` 两种形式：`LIMIT 10, 20`（offset=10, count=20）、`LIMIT 20 OFFSET 10`。
- 8.0.18+ 支持 `LATERAL (SELECT ...) alias` 派生表引用左侧表；`JSON_TABLE(expr, path COLUMNS (...)) AS jt` 出现在 `FROM`。
- 锁读：`FOR UPDATE` / `FOR SHARE`（8.0 新语法；`LOCK IN SHARE MODE` 为旧语法）、`OF table` 限定表、`NOWAIT`、`SKIP LOCKED`（仅锁定读/部分场景）。
- 窗口函数：`func(...) OVER ( [PARTITION BY ...] [ORDER BY ...] [frame] )`，`WINDOW w AS (...)` 命名窗口；支持 `ROWS`/`RANGE` 帧、`ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW`、`EXCLUDE` 等。
- 集合运算：`UNION [ALL | DISTINCT]`、`INTERSECT [ALL | DISTINCT]`（8.0.31+）、`EXCEPT [ALL | DISTINCT]`（8.0.31+）；优先级 `INTERSECT` > `UNION`/`EXCEPT`，可用括号。
- CTE 支持递归：`WITH RECURSIVE cte AS (...) SELECT ...`；`cte` 可多列；递归成员用 `UNION ALL`/`UNION`。
- `GROUP BY ... WITH ROLLUP`（`WITH ROLLUP` 不能与 `ORDER BY` 混用带来的限制视版本）；`ANY_VALUE()`、`ONLY_FULL_GROUP_BY` 影响非聚合列。
- 标准 `SELECT` 表达式支持 `CASE`、`CAST(... AS ...)`、`CONVERT(expr, type)`、`COLLATE`、`INTERVAL expr unit`、`IS [NOT] NULL`、`REGEXP`/`RLIKE`、`JSON_EXTRACT`、`->`/`->>`。

### 3.2 FROM 与连接

```sql
table_references:
    escaped_table_reference [ ,...n ]

escaped_table_reference:
    table_factor
  | { OJ table_reference }

table_factor:
    [ db_name . ] tbl_name [ PARTITION ( partition_names ) ]
        [ [ AS ] alias ]
        [ index_hint [ ,...n ] ]
  | table_subquery [ [ AS ] alias ] [ ( column_alias [ ,...n ] ) ]
  | ( table_references )
  | JSON_TABLE ( expr , path COLUMNS ( column_list ) ) [ AS ] alias
  | LATERAL ( subquery ) [ AS ] alias

joined_table:
    table_reference { [ INNER | CROSS ] JOIN table_factor [ join_condition ]
                    | STRAIGHT_JOIN table_factor [ ON join_condition ]
                    | LEFT [ OUTER ] JOIN table_factor join_condition
                    | RIGHT [ OUTER ] JOIN table_factor join_condition
                    | NATURAL [ LEFT [ OUTER ] | RIGHT [ OUTER ] ] JOIN table_factor
                    | { OJ table_factor LEFT OUTER JOIN table_factor ON ... }
                    } [ ,...n ]

join_condition:
    ON conditional_expr | USING ( column_list )
```

- **MySQL 不支持 `FULL OUTER JOIN`**（需要等价改写为 `LEFT JOIN UNION RIGHT JOIN`）；不支持 `CROSS APPLY`/`OUTER APPLY`（用 `LATERAL` 或 `JOIN` 子查询代替）；不支持 `CROSS JOIN ... ON`（`ON` 仅条件连接语法）。
- `STRAIGHT_JOIN` 强制按 FROM 顺序连接。
- `NATURAL JOIN` 自动按同名同类型列连接。
- 表别名后不能写 MSSQL 风格 `WITH (NOLOCK)`；MySQL 索引提示在表别名之后、`WHERE` 之前，见 6.1。

### 3.3 索引提示（Index Hints，表级别）

```sql
tbl_name [ [ AS ] alias ] [ index_hint [ ,...n ] ]

index_hint:
    USE    { INDEX | KEY } [ FOR { JOIN | ORDER BY | GROUP BY } ] ( index_list )
  | IGNORE { INDEX | KEY } [ FOR { JOIN | ORDER BY | GROUP BY } ] ( index_list )
  | FORCE  { INDEX | KEY } [ FOR { JOIN | ORDER BY | GROUP BY } ] ( index_list )

index_list: index_name [ ,...n ]
```

示例：`SELECT * FROM users USE INDEX (idx_status) WHERE status = 'active'`；`FROM orders FORCE INDEX (idx_user_id)`；`USE INDEX ()` 表示不使用索引（全表扫描）。位置：紧跟表名/别名后，可重复多个提示（如先 `USE INDEX` 再 `FORCE INDEX FOR ORDER BY`）。

### 3.4 优化器提示（Optimizer Hints，`/*+ ... */`）

```sql
SELECT /*+ MAX_EXECUTION_TIME(1000) NO_MERGE(t1) BKA(t1) */ ...
```

- 必须紧跟语句关键字（`SELECT`/`UPDATE`/`INSERT`/`DELETE`/`REPLACE`）之后，写成 `/*+ hint [ hint ... ] */`，多个提示空格分隔。
- 提示参数可带表名/查询块名：`NO_MERGE(t1)`、`JOIN_ORDER(t1,t2)`、`SEMIJOIN(@qb1 MATERIALIZATION)` 等。
- 常用提示：
  - 优化器控制：`NO_MERGE`、`MERGE`、`SEMIJOIN`、`NO_SEMIJOIN`、`SUBQUERY`、`NO_SUBQUERY`、`HASH_JOIN`、`NO_HASH_JOIN`、`BKA`、`NO_BKA`、`BNL`、`NO_BNL`、`INDEX_MERGE`、`NO_INDEX_MERGE`、`JOIN_ORDER`、`JOIN_PREFIX`、`JOIN_SUFFIX`、`NO_RANGE_OPTIMIZATION`、`SKIP_SCAN`、`NO_SKIP_SCAN`、`SET_VAR`、`RESOURCE_GROUP`、`QB_NAME`；
  - 单查询：`MAX_EXECUTION_TIME(N)`（毫秒，仅 SELECT）、`NO_ICP`、`NO_BNL`、`NO_PREFETCH`；
  - 计划固定/交换：`INDEX_MERGE`、`JOIN_INDEX`、`GROUP_INDEX`、`ORDER_INDEX`、`GROUP_INDEX` 等；
  - 8.0/8.4 更新项以官方 “Optimizer Hints” 列表为准。
- `SET_VAR(var=value)`：例如 `/*+ SET_VAR(sort_buffer_size = 16M) */`。
- 与索引提示区别：`/*+ ... */` 是优化器提示；`USE/FORCE/IGNORE INDEX (...)` 是索引提示；`/*! ... */` 是可执行注释（版本条件）。

### 3.5 其他查询形式

- `SELECT ... INTO OUTFILE 'file' [CHARACTER SET cs] [FIELDS TERMINATED BY ...] [LINES TERMINATED BY ...]`。
- `SELECT ... INTO DUMPFILE 'file'`。
- `SELECT ... FOR UPDATE [OF t1,t2] [NOWAIT|SKIP LOCKED]`。
- `TABLE t [ORDER BY ...] [LIMIT ...]`（8.0.19+，等价 `SELECT * FROM t` 但支持更少子句）。
- `VALUES ROW(1,2), ROW(3,4)` 作为表值构造器（8.0.19+）。
- `JSON_TABLE`：
  ```sql
  SELECT jt.*
  FROM users,
       JSON_TABLE(profile, '$.items[*]' COLUMNS (
           item_id INT PATH '$.id',
           title VARCHAR(100) PATH '$.title' DEFAULT 'n/a' ON EMPTY
       )) AS jt
  WHERE jt.item_id > 0;
  ```
- `WITH` 后面不可跟表提示；CTE 可与 `INSERT`/`UPDATE`/`DELETE` 组合（如 `WITH cte AS (...) DELETE FROM t JOIN cte ...`）。

---

## 4. DML 语句

### 4.1 INSERT

```sql
INSERT [ LOW_PRIORITY | DELAYED | HIGH_PRIORITY ] [ IGNORE ]
    [ INTO ] tbl_name [ PARTITION ( partition_names ) ]
    [ ( col_name [ ,...n ] ) ]
    { VALUES | VALUE } ( { DEFAULT | NULL | expr } [ ,...n ] ) [ ,...n ]
    [ AS row_alias [ ( col_alias [ ,...n ] ) ] ]
    [ ON DUPLICATE KEY UPDATE assignment_list ]
    [ ; ]

INSERT [ LOW_PRIORITY | HIGH_PRIORITY ] [ IGNORE ]
    [ INTO ] tbl_name [ PARTITION ( partition_names ) ]
    [ ( col_name [ ,...n ] ) ]
    SET col_name = { DEFAULT | NULL | expr } [ ,...n ]
    [ AS row_alias [ ( col_alias [ ,...n ] ) ] ]
    [ ON DUPLICATE KEY UPDATE assignment_list ]

INSERT [ LOW_PRIORITY | HIGH_PRIORITY ] [ IGNORE ]
    [ INTO ] tbl_name [ PARTITION ( partition_names ) ]
    [ ( col_name [ ,...n ] ) ]
    { SELECT ... | TABLE tbl_name | ( SELECT ... UNION ... ) }
    [ ON DUPLICATE KEY UPDATE assignment_list ]

assignment_list:
    col_name = expr [ , col_name = expr ] [ ,...n ]
```

- `ON DUPLICATE KEY UPDATE`：主键/唯一键冲突时更新；8.0.20+ 推荐行别名 `INSERT INTO t (a,b) VALUES (1,2) AS new ON DUPLICATE KEY UPDATE b = new.b`，旧式 `VALUES(col)` 已弃用但仍可用。
- `INSERT IGNORE`：忽略重复键/类型转换等可忽略错误并产生 warning。
- `INSERT ... SELECT` 可带 `ON DUPLICATE KEY UPDATE`；`INSERT ... SELECT` 与 `VALUES` 不能混用。
- `DELAYED` 仅部分存储引擎（MyISAM）有效，8.x 中为可解析关键字但通常被忽略/不支持。
- `DEFAULT` 关键字在 `VALUES (DEFAULT, ...)` 使用；`DEFAULT(col)` 函数返回列默认值。
- 自增列 `AUTO_INCREMENT` 可显式写入（`SET sql_mode` 相关）；`LAST_INSERT_ID()` 取值。

### 4.2 REPLACE

```sql
REPLACE [ LOW_PRIORITY | DELAYED ] [ INTO ]
    tbl_name [ PARTITION ( partition_names ) ]
    [ ( col_name [ ,...n ] ) ]
    { VALUES | VALUE } ( ... ) [ ,...n ]

REPLACE [ LOW_PRIORITY | DELAYED ] [ INTO ] tbl_name
    [ ( col_name [ ,...n ] ) ]
    SET col_name = expr [ ,...n ]

REPLACE [ LOW_PRIORITY | DELAYED ] [ INTO ] tbl_name
    [ ( col_name [ ,...n ] ) ]
    SELECT ...
```

- `REPLACE` = 冲突时先 `DELETE` 再 `INSERT`（会触发删除触发器/外键级联）；与 `INSERT ... ON DUPLICATE KEY UPDATE` 语义不同，慎用。

### 4.3 UPDATE

```sql
-- 单表
UPDATE [ LOW_PRIORITY ] [ IGNORE ]
    tbl_name [ PARTITION ( partition_names ) ]
    SET assignment_list
    [ WHERE where_condition ]
    [ ORDER BY ... ]
    [ LIMIT row_count ]

-- 多表
UPDATE [ LOW_PRIORITY ] [ IGNORE ]
    table_references
    SET assignment_list
    [ WHERE where_condition ]

assignment_list:
    assignment [ , assignment ] [ ,...n ]
assignment:
    col_name = { value | [ row_subquery ] }
  | col_name = DEFAULT
```

- 多表 `UPDATE t1 JOIN t2 ON ... SET t1.c = t2.c WHERE ...`；不能同时使用 `ORDER BY`/`LIMIT` 与多表更新。
- 支持复合赋值 `+=`、`-=`、`*=`、`/=`、`%=`、`&=`、`|=`、`^=`（旧版本/部分运算符需按实际版本确认）。
- `UPDATE ... JOIN` 中 `LOW_PRIORITY` 多表不适用。
- `UPDATE ... ORDER BY ... LIMIT n` 单表定向更新（注意 `sql_safe_updates`）。

### 4.4 DELETE

```sql
DELETE [ LOW_PRIORITY ] [ QUICK ] [ IGNORE ]
    FROM tbl_name [ PARTITION ( partition_names ) ]
    [ WHERE where_condition ]
    [ ORDER BY ... ]
    [ LIMIT row_count ]

-- 多表形式 1：DELETE t1 FROM t1 JOIN t2 ...
DELETE [ LOW_PRIORITY ] [ QUICK ] [ IGNORE ]
    tbl_name [ .* ] [ , tbl_name [ .* ] ... ]
    FROM table_references
    [ WHERE where_condition ]

-- 多表形式 2：DELETE FROM t1 USING t1 JOIN ...
DELETE [ LOW_PRIORITY ] [ QUICK ] [ IGNORE ]
    FROM tbl_name [ .* ] [ , tbl_name [ .* ] ... ]
    USING table_references
    [ WHERE where_condition ]
```

- 单表 `DELETE FROM t ...`；`DELETE t FROM t JOIN ...`；`DELETE FROM t USING ...`。
- `TRUNCATE TABLE` 不是 DML（DDL，隐式提交，重置 `AUTO_INCREMENT`，不能带 `WHERE`）。

### 4.5 LOAD DATA / LOAD XML

```sql
LOAD DATA [ LOW_PRIORITY | CONCURRENT ] [ LOCAL ]
    INFILE 'file_name'
    [ REPLACE | IGNORE ]
    INTO TABLE tbl_name [ PARTITION ( partition_names ) ]
    [ CHARACTER SET charset_name ]
    [ { FIELDS | COLUMNS }
        [ TERMINATED BY 'string' ]
        [ [ OPTIONALLY ] ENCLOSED BY 'char' ]
        [ ESCAPED BY 'char' ]
    ]
    [ LINES
        [ STARTING BY 'string' ]
        [ TERMINATED BY 'string' ]
    ]
    [ IGNORE number LINES ]
    [ ( col_name_or_user_var [ ,...n ] ) ]
    [ SET col_name = expr [ ,...n ] ]

LOAD XML [ LOW_PRIORITY | CONCURRENT ] [ LOCAL ]
    INFILE 'file_name'
    [ REPLACE | IGNORE ]
    INTO TABLE tbl_name [ PARTITION ( partition_names ) ]
    [ CHARACTER SET charset_name ]
    [ ROWS IDENTIFIED BY '<tagname>' ]
    [ ( col_name_or_user_var [ ,...n ] ) ]
    [ SET col_name = expr [ ,...n ] ]
```

### 4.6 其它 DML

- `DO expr [ ,...n ]`：执行表达式丢弃结果（常用于 `GET_LOCK` 等）。
- `CALL sp_name ( [ parameter [ ,...n ] ] )`：调用存储过程（MySQL **有 `CALL`**，与 MSSQL 的 `EXEC` 不同）。
- `HANDLER tbl_name OPEN [ AS alias ]`、`HANDLER tbl_name READ index_name { FIRST | NEXT | PREV | LAST | = | <= | >= | < | > } ( value_list ) [ WHERE ... ] [ LIMIT ... ]`、`HANDLER tbl_name CLOSE`。
- `VALUES ROW(1,2), ROW(3,4)` 作为独立语句/派生表。

---

## 5. DDL 语句

### 5.1 数据库

```sql
CREATE { DATABASE | SCHEMA } [ IF NOT EXISTS ] db_name
    [ DEFAULT ] CHARACTER SET [ = ] charset_name
    [ [ DEFAULT ] COLLATE [ = ] collation_name
    [ ENCRYPTION [ = ] { 'Y' | 'N' } ] ]

ALTER { DATABASE | SCHEMA } db_name
    [ CHARACTER SET [ = ] charset_name
    | COLLATE [ = ] collation_name
    | ENCRYPTION [ = ] { 'Y' | 'N' }
    | READ ONLY = { DEFAULT | 0 | 1 } ]

DROP { DATABASE | SCHEMA } [ IF EXISTS ] db_name
USE db_name
```

- MySQL 的 `SCHEMA` 是 `DATABASE` 同义词；没有 MSSQL 那种库内独立 schema，因此 `db.table` 即 `schema.table`。
- `CREATE DATABASE` 后 `USE db` 切换默认库；连接参数 `database` 可预设。

### 5.2 CREATE TABLE

```sql
CREATE [ TEMPORARY ] TABLE [ IF NOT EXISTS ]
    tbl_name
    [ ( create_definition [ ,...n ] ) ]
    [ table_options ]
    [ partition_options ]

CREATE [ TEMPORARY ] TABLE [ IF NOT EXISTS ]
    tbl_name
    [ LIKE old_tbl_name ]

CREATE [ TEMPORARY ] TABLE [ IF NOT EXISTS ] tbl_name
    [ ( create_definition [ ,...n ] ) ]
    [ table_options ]
    [ partition_options ]
    AS select_statement

create_definition: {
    col_name column_definition
  | [ CONSTRAINT [ symbol ] ] PRIMARY KEY [ index_type ] ( key_part [ ,...n ] )
      [ index_option ] [ ,...n ]
  | [ CONSTRAINT [ symbol ] ] UNIQUE [ INDEX | KEY ] [ index_name ]
      [ index_type ] ( key_part [ ,...n ] ) [ index_option ] [ ,...n ]
  | [ CONSTRAINT [ symbol ] ] FOREIGN KEY [ index_name ] ( key_part [ ,...n ] )
      REFERENCES tbl_name ( key_part [ ,...n ] )
      [ MATCH { FULL | PARTIAL | SIMPLE } ]
      [ ON DELETE reference_option ]
      [ ON UPDATE reference_option ]
  | [ CONSTRAINT [ symbol ] ] CHECK ( expr ) [ [ NOT ] ENFORCED ]
  | { INDEX | KEY } [ index_name ] [ index_type ] ( key_part [ ,...n ] )
      [ index_option ] [ ,...n ]
  | [ FULLTEXT | SPATIAL ] { INDEX | KEY } [ index_name ]
      ( key_part [ ,...n ] ) [ index_option ] [ ,...n ]
}

column_definition: {
    data_type [ NOT NULL | NULL ] [ DEFAULT { default_value | ( expr ) } ]
      [ VISIBLE | INVISIBLE ]
      [ AUTO_INCREMENT ]
      [ UNIQUE [ KEY ] | [ PRIMARY ] KEY ]
      [ COMMENT 'string' ]
      [ COLLATE collation_name ]
      [ COLUMN_FORMAT { FIXED | DYNAMIC | DEFAULT } ]
      [ ENGINE_ATTRIBUTE [ = ] 'string' ]
      [ STORAGE { DISK | MEMORY } ]
      [ SRID srid ]
      [ CHECK ( expr ) [ [ NOT ] ENFORCED ] ]
      [ REFERENCES tbl_name ( col_name [ ,...n ] )
          [ MATCH ... ] [ ON DELETE ... ] [ ON UPDATE ... ] ]
      [ [ GENERATED ALWAYS ] AS ( expr )
          [ VIRTUAL | STORED ] [ NOT NULL | NULL ]
          [ UNIQUE [ KEY ] ] [ PRIMARY KEY ]
          [ COMMENT 'string' ] ]
      [ CONSTRAINT [ symbol ] ... ]
}

key_part:
    col_name [ ( sub_part ) ] [ ASC | DESC ]
  | ( expr ) [ ASC | DESC ]          -- 8.0.13+ 函数索引

index_type:
    USING { BTREE | HASH }

index_option:
    KEY_BLOCK_SIZE [ = ] value
  | index_type
  | WITH PARSER parser_name
  | COMMENT 'string'
  | { VISIBLE | INVISIBLE }
  | ENGINE_ATTRIBUTE [ = ] 'string'
  | SECONDARY_ENGINE_ATTRIBUTE [ = ] 'string'

reference_option:
    RESTRICT | CASCADE | SET NULL | NO ACTION | SET DEFAULT
```

常用 `table_options`（逗号分隔，可任意顺序）：

| 选项 | 取值示例 | 说明 |
| --- | --- | --- |
| `ENGINE [=]` | `InnoDB`、`MyISAM`、`MEMORY`、`CSV`、`ARCHIVE` | 存储引擎 |
| `AUTO_INCREMENT [=]` | `1000` | 自增起始值 |
| `[DEFAULT] CHARACTER SET [=]` / `CHARSET` | `utf8mb4` | 表默认字符集（列未指定时继承） |
| `[DEFAULT] COLLATE [=]` | `utf8mb4_0900_ai_ci` | 表默认排序规则 |
| `COMMENT [=]` | `'订单表'` | 表注释 |
| `ROW_FORMAT [=]` | `DEFAULT`、`DYNAMIC`、`FIXED`、`COMPRESSED`、`REDUNDANT`、`COMPACT` | 行格式 |
| `KEY_BLOCK_SIZE [=]` | `8` | InnoDB 压缩页大小 |
| `COMPRESSION [=]` | `'ZLIB'`、`'LZ4'`、`'NONE'` | 页压缩 |
| `DATA DIRECTORY [=]` / `INDEX DIRECTORY [=]` | `'/path/'` | 表/索引数据目录（InnoDB 限制） |
| `ENCRYPTION [=]` | `'Y'`/`'N'` | 表空间加密（需插件/密钥） |
| `STATS_AUTO_RECALC` / `STATS_PERSISTENT` / `STATS_SAMPLE_PAGES` | `DEFAULT`/`0`/`1`/`n` | 统计信息行为 |
| `AVG_ROW_LENGTH`、`MAX_ROWS`、`MIN_ROWS`、`PACK_KEYS`、`DELAY_KEY_WRITE`、`CHECKSUM`、`INSERT_METHOD`、`UNION`、`TABLESPACE` | — | 引擎相关（MyISAM 等） |
| `SECONDARY_ENGINE_ATTRIBUTE [=]` / `ENGINE_ATTRIBUTE [=]` | `'...'` | 二级引擎属性 |

分区选项（InnoDB/NDB）：

```sql
PARTITION BY
    { [LINEAR] HASH ( expr ) [ ALGORITHM = { DEFAULT | 1 | 2 } ]
    | [LINEAR] KEY [ ALGORITHM = { DEFAULT | 1 | 2 } ] ( column_list )
    | RANGE ( expr ) | RANGE COLUMNS ( column_list )
    | LIST ( expr )  | LIST COLUMNS ( column_list ) }
[ PARTITIONS num ]
[ SUBPARTITION BY { [LINEAR] HASH (expr) | [LINEAR] KEY (column_list) }
    [ SUBPARTITIONS num ] ]
[ ( PARTITION partition_name
      [ VALUES { LESS THAN { ( expr_list ) | MAXVALUE }
               | IN ( value_list ) } ]
      [ [STORAGE] ENGINE [=] engine_name ]
      [ COMMENT [=] 'string' ]
      [ DATA DIRECTORY [=] 'dir' ] [ INDEX DIRECTORY [=] 'dir' ]
      [ MAX_ROWS [=] n ] [ MIN_ROWS [=] n ] [ TABLESPACE [=] ts ]
      [ , PARTITION ... ] ) ]
```

- 主键/唯一键必须包含分区列（按 RANGE/LIST 等分区时）。
- 表选项可写在 `)` 后、分区子句前，逗号分隔，如 `ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='t'`。
- 外键要求双方 InnoDB（或 NDB）且引用列有索引；`SET DEFAULT` 不被 InnoDB 支持（仅解析）；`CHECK` 约束 8.0.16+ 强制执行（`NOT ENFORCED` 可关闭）。
- 生成列：`GENERATED ALWAYS AS (expr) [VIRTUAL|STORED]`；可索引；`VIRTUAL` 不可显式插入；`STORED` 占存储。
- `CREATE TABLE t LIKE other` 复制表结构（不含外键？包含部分索引/属性，按文档）；`CREATE TABLE t AS SELECT` 建表并灌数据（不复制索引/约束）。

### 5.3 ALTER TABLE

```sql
ALTER TABLE tbl_name
    [ alter_option [ , alter_option ] ... ]
    [ partition_options ]

alter_option: {
    table_options                          -- 引擎/字符集/注释等，同 CREATE TABLE
  | ADD [ COLUMN ] col_name column_definition
        [ FIRST | AFTER col_name ]
  | ADD [ COLUMN ] ( col_name column_definition [ ,...n ] )
  | ADD { INDEX | KEY } [ index_name ] [ index_type ] ( key_part [ ,...n ] )
        [ index_option ] ...
  | ADD [ FULLTEXT | SPATIAL ] { INDEX | KEY } [ index_name ]
        ( key_part [ ,...n ] ) [ index_option ] ...
  | ADD [ CONSTRAINT [ symbol ] ]
        PRIMARY KEY [ index_type ] ( key_part [ ,...n ] ) [ index_option ] ...
  | ADD [ CONSTRAINT [ symbol ] ]
        UNIQUE [ INDEX | KEY ] [ index_name ] [ index_type ]
        ( key_part [ ,...n ] ) [ index_option ] ...
  | ADD [ CONSTRAINT [ symbol ] ] FOREIGN KEY [ index_name ]
        ( key_part [ ,...n ] ) REFERENCES tbl_name ( key_part [ ,...n ] )
        [ ON DELETE ... ] [ ON UPDATE ... ]
  | ADD [ CONSTRAINT [ symbol ] ] CHECK ( expr ) [ [ NOT ] ENFORCED ]
  | ALTER [ COLUMN ] col_name { SET DEFAULT { literal | ( expr ) }
                             | DROP DEFAULT
                             | SET { VISIBLE | INVISIBLE } }
  | CHANGE [ COLUMN ] old_col_name new_col_name column_definition
        [ FIRST | AFTER col_name ]
  | MODIFY [ COLUMN ] col_name column_definition
        [ FIRST | AFTER col_name ]
  | DROP [ COLUMN ] col_name
  | DROP { INDEX | KEY } index_name
  | DROP PRIMARY KEY
  | DROP FOREIGN KEY fk_symbol
  | DROP CONSTRAINT constraint_symbol
  | DROP CHECK constraint_symbol
  | RENAME COLUMN old_col_name TO new_col_name
  | RENAME { INDEX | KEY } old_index_name TO new_index_name
  | RENAME [ TO | AS ] new_tbl_name
  | ALTER INDEX index_name { VISIBLE | INVISIBLE }
  | CONVERT TO CHARACTER SET charset_name [ COLLATE collation_name ]
  | [ DEFAULT ] CHARACTER SET [ = ] charset_name
  | [ DEFAULT ] COLLATE [ = ] collation_name
  | { ENABLE | DISABLE } KEYS
  | { DISCARD | IMPORT } TABLESPACE
  | FORCE
  | ORDER BY { col_name | expr } [ ASC | DESC ] [ ,...n ]
  | ALGORITHM [ = ] { DEFAULT | INPLACE | COPY }
  | LOCK [ = ] { DEFAULT | NONE | SHARED | EXCLUSIVE }
  | PARTITION BY ... / REMOVE PARTITIONING          -- 重新分区
  | ADD PARTITION ( partition_definition )
  | DROP PARTITION partition_names
  | TRUNCATE PARTITION { partition_names | ALL }
  | COALESCE PARTITION number
  | REORGANIZE PARTITION partition_names INTO ( partition_definitions )
  | EXCHANGE PARTITION partition_name WITH TABLE tbl_name [ WITHOUT VALIDATION ]
  | ANALYZE PARTITION ... | CHECK PARTITION ... | OPTIMIZE PARTITION ...
  | REBUILD PARTITION ... | REPAIR PARTITION ...
  | REMOVE PARTITIONING
  | SECONDARY_ENGINE [ = ] engine_name / SECONDARY_LOAD / SECONDARY_UNLOAD
}
```

- `ALGORITHM=INPLACE/COPY`、`LOCK=NONE/SHARED/EXCLUSIVE` 位于语句末尾；`ALGORITHM` 和 `LOCK` 可用逗号连接（`ALGORITHM=INPLACE, LOCK=NONE`）。
- 修改列定义用 `MODIFY COLUMN`（不能改列名）或 `CHANGE COLUMN`（同时改名）；8.0 支持 `RENAME COLUMN old TO new` 仅改名。
- `ADD COLUMN ... FIRST` / `AFTER col` 调整列顺序（InnoDB 在线 DDL 视版本支持）。
- `ALTER TABLE ... DROP INDEX`、`DROP PRIMARY KEY`、`DROP FOREIGN KEY`（需知道约束名；MySQL 8.0.19+ `DROP CONSTRAINT` 可删 CHECK/外键/唯一约束）。
- 多操作逗号分隔：`ALTER TABLE t ADD COLUMN c INT, ADD INDEX idx_c (c), ENGINE=InnoDB`。
- `ALTER TABLE ... ADD FULLTEXT INDEX ft (body) WITH PARSER ngram`。
- 分区操作频繁场景：`ALTER TABLE t REORGANIZE PARTITION p0 INTO (...)`、`EXCHANGE PARTITION`。

### 5.4 CREATE INDEX（重点）

```sql
CREATE [ UNIQUE | FULLTEXT | SPATIAL ] INDEX index_name
    [ index_type ]
    ON tbl_name ( key_part [ ,...n ] )
    [ index_option [ ,...n ] ]
    [ algorithm_option | lock_option ] ...

key_part:
    col_name [ ( sub_part ) ] [ ASC | DESC ]
  | ( expr ) [ ASC | DESC ]                  -- 8.0.13+ 函数索引，括号必须保留

index_type:
    USING { BTREE | HASH }

index_option:
    KEY_BLOCK_SIZE [ = ] value
  | USING { BTREE | HASH }
  | WITH PARSER parser_name
  | COMMENT 'string'
  | { VISIBLE | INVISIBLE }
  | ENGINE_ATTRIBUTE [ = ] 'string'
  | SECONDARY_ENGINE_ATTRIBUTE [ = ] 'string'

algorithm_option:
    ALGORITHM [ = ] { DEFAULT | INPLACE | COPY }

lock_option:
    LOCK [ = ] { DEFAULT | NONE | SHARED | EXCLUSIVE }
```

- `CREATE INDEX ` 后是**索引名标识符**（不应弹出关键字）；随后 `[USING BTREE|HASH]`，然后必须是 `ON`，再表名、`(` key_part 列表 `)`。
- `key_part` 支持前缀长度 `name(20)`（字符串/二进制列）、`ASC`/`DESC`（8.0 起优化器可使用降序索引）、函数索引 `((col1 + col2))`（外层括号用于表达式）。
- 索引选项（`index_option`）在 `)` 后任意顺序出现，可重复/组合：`KEY_BLOCK_SIZE = 8`、`USING BTREE`（与索引类型二选一/一致）、`WITH PARSER ngram`（FULLTEXT）、`COMMENT '...'`、`VISIBLE`/`INVISIBLE`（8.0 不可见索引）、`ENGINE_ATTRIBUTE = '...'`、`SECONDARY_ENGINE_ATTRIBUTE = '...'`。
- 语句末尾 `ALGORITHM [=] {DEFAULT|INPLACE|COPY}` 与 `LOCK [=] {DEFAULT|NONE|SHARED|EXCLUSIVE}`（DTL 并发控制），与索引选项区分：`index_option` 在前，`algorithm/lock` 在最后（也可用逗号连接）。
- MySQL 没有 `WITH (ONLINE = ON)` 这种索引选项；MySQL 的在线 DDL 使用 `ALGORITHM=INPLACE, LOCK=NONE`（不要套用 MSSQL 的 `WITH (...)` 索引选项）。
- 示例：
  ```sql
  CREATE UNIQUE INDEX idx_users_email ON users (email(191) ASC)
      USING BTREE
      KEY_BLOCK_SIZE = 8
      COMMENT 'email unique'
      VISIBLE
      ALGORITHM = INPLACE LOCK = NONE;
  ```
- **FULLTEXT**：`CREATE FULLTEXT INDEX ft_body ON articles (title, body) WITH PARSER ngram;`；只能 InnoDB/MyISAM；不支持前缀长度/函数表达式。
- **SPATIAL**：`CREATE SPATIAL INDEX sp_location ON places (location);` 列必须 `NOT NULL` 且 InnoDB/MyISAM；5.7+ InnoDB 支持。
- **函数索引**：`CREATE INDEX idx_lower_name ON users ((LOWER(name)));`；表达式必须用括号包裹，不能引用外部列/子查询等。
- **ALTER TABLE 等价写法**：`ALTER TABLE t ADD INDEX idx (col)`、`ADD UNIQUE KEY uk (col)`、`ADD FULLTEXT INDEX ft (col)`、`ADD SPATIAL INDEX sp (col)`，索引选项同样适用。
- **DROP INDEX**：
  ```sql
  DROP INDEX index_name ON tbl_name
      [ ALGORITHM [ = ] { DEFAULT | INPLACE | COPY } ]
      [ LOCK [ = ] { DEFAULT | NONE | SHARED | EXCLUSIVE } ]
  -- 或
  ALTER TABLE tbl_name DROP INDEX index_name
  ```
  必须带 `ON tbl_name`（与 MSSQL `DROP INDEX idx ON tbl` 一致但无 `ON` 可选省略）。
- **ALTER TABLE ... RENAME INDEX old TO new** 重命名索引（8.0 支持；InnoDB 在线）。
- `SHOW INDEX FROM tbl_name` 查看索引。

### 5.5 视图

```sql
CREATE [ OR REPLACE ]
    [ ALGORITHM = { UNDEFINED | MERGE | TEMPTABLE } ]
    [ DEFINER = { user | CURRENT_USER } [ @ host ] ]
    [ SQL SECURITY { DEFINER | INVOKER } ]
    VIEW view_name [ ( column_name [ ,...n ] ) ]
    AS select_statement
    [ WITH [ CASCADED | LOCAL ] CHECK OPTION ]

ALTER
    [ ALGORITHM = { UNDEFINED | MERGE | TEMPTABLE } ]
    [ DEFINER = ... ] [ SQL SECURITY ... ]
    VIEW view_name [ ( column_name [ ,...n ] ) ]
    AS select_statement
    [ WITH [ CASCADED | LOCAL ] CHECK OPTION ]

CREATE OR REPLACE ... VIEW ...   -- MySQL 支持 CREATE OR REPLACE VIEW
DROP VIEW [ IF EXISTS ] view_name [ ,...n ] [ RESTRICT | CASCADE ]
```

- `ALGORITHM` 位置在 `DEFINER` 前可选；`DEFINER = 'user'@'host'` 或 `CURRENT_USER`；`SQL SECURITY` 决定执行权限。
- 视图可更新条件：单表、无聚合/`DISTINCT`/`GROUP BY`/`UNION`/子查询等；`WITH CHECK OPTION` 检查 `WHERE` 条件，`CASCADED` 递归检查依赖视图，`LOCAL` 仅当前视图。
- `SHOW CREATE VIEW` 查看定义；`information_schema.VIEWS`。
- MySQL 8.0 支持 `WITH CHECK OPTION` 与 CTE；视图内不可用临时表/参数。

### 5.6 存储过程与函数

```sql
CREATE [ DEFINER = { user | CURRENT_USER } [ @ host ] ]
    PROCEDURE [ IF NOT EXISTS ] sp_name ( [ procedure_parameter [ ,...n ] ] )
    [ characteristic ... ]
    routine_body

procedure_parameter:
    [ IN | OUT | INOUT ] param_name type
  | param_name type

CREATE [ DEFINER = ... ]
    FUNCTION [ IF NOT EXISTS ] func_name ( [ func_parameter [ ,...n ] ] )
    RETURNS type
    [ characteristic ... ]
    routine_body

func_parameter:
    param_name type

characteristic:
    COMMENT 'string'
  | LANGUAGE SQL
  | [ NOT ] DETERMINISTIC
  | { CONTAINS SQL | NO SQL | READS SQL DATA | MODIFIES SQL DATA }
  | SQL SECURITY { DEFINER | INVOKER }

routine_body:
    valid_sql_statement [ ; ] [ ...n ]
  | BEGIN [ ... ] END

ALTER PROCEDURE / ALTER FUNCTION ...   -- 修改 characteristic / 重定义
DROP { PROCEDURE | FUNCTION } [ IF EXISTS ] sp_name
SHOW CREATE { PROCEDURE | FUNCTION } sp_name
SHOW { PROCEDURE | FUNCTION } STATUS [ LIKE 'pattern' | WHERE ... ]
```

- **参数**：存储过程 `IN`（默认）、`OUT`、`INOUT`；函数参数默认 `IN`。MySQL 存储过程没有默认参数值（`DEFAULT` 不支持；MariaDB 支持）。
- 函数必须 `RETURNS type` 并在函数体 `RETURN expr`；函数内不能返回结果集（不能有裸 `SELECT` 返回 rows）。
- 复合语句需 `DELIMITER` 切换（客户端层）：
  ```sql
  DELIMITER $$
  CREATE PROCEDURE p(IN id INT)
  BEGIN
    DECLARE v_name VARCHAR(50);
    SELECT name INTO v_name FROM users WHERE id = id LIMIT 1;
    SELECT v_name;
  END$$
  DELIMITER ;
  ```
- 专用语句（只允许在存储程序体中使用）：
  - 变量：`DECLARE var_name [ ,...n ] type [ DEFAULT value ]`；`SET var_name = expr`；`SELECT ... INTO var_name`。
  - 条件：`DECLARE condition_name CONDITION FOR { SQLSTATE 'sqlstate' | mysql_error_code }`。
  - 处理器：`DECLARE { CONTINUE | EXIT | UNDO } HANDLER FOR condition_value [ ,...n ] sp_statement`；`condition_value`：`SQLSTATE [VALUE] '...'`、`mysql_error_code`、`SQLWARNING`、`NOT FOUND`、`SQLEXCEPTION`、条件名。
  - 游标：`DECLARE cur_name [ INSENSITIVE ] [ SCROLL ] CURSOR FOR select_statement`；`OPEN`、`FETCH [NEXT|PRIOR|FIRST|LAST|ABSOLUTE n|RELATIVE n] FROM`、`CLOSE`；游标只读/不可更新。
  - 条件退出：`SIGNAL { SQLSTATE '...' | condition_name } [ SET information_item = expr [ ,...n ] ]`；`RESIGNAL [signal_value] [ SET ... ]`；`GET [ CURRENT | STACKED ] DIAGNOSTICS ...`。
  - 流程控制：
    ```sql
    IF search_condition THEN statement_list
      [ ELSEIF search_condition THEN statement_list ] ...
      [ ELSE statement_list ]
    END IF

    CASE case_value
      WHEN when_value THEN statement_list ...
      [ ELSE statement_list ]
    END CASE
    -- 或 CASE WHEN search_condition THEN ... END CASE

    [ begin_label: ] LOOP statement_list END LOOP [ end_label ]

    [ begin_label: ] REPEAT statement_list
      UNTIL search_condition
    END REPEAT [ end_label ]

    [ begin_label: ] WHILE search_condition DO statement_list
    END WHILE [ end_label ]

    LEAVE label;    ITERATE label;    RETURN expr;
    ```
    注：MySQL 存储程序没有原生 `FOR` 循环（MariaDB 有 `FOR`）。
- `DROP PROCEDURE`/`DROP FUNCTION` 需指定库或当前默认库；函数/过程中可 `CALL` 其他过程。
- `DEFINER` 影响权限；`SQL SECURITY INVOKER` 以调用者权限执行。

### 5.7 触发器

```sql
CREATE [ DEFINER = user [ @ host ] ]
    TRIGGER [ IF NOT EXISTS ] trigger_name
    { BEFORE | AFTER } { INSERT | UPDATE | DELETE }
    ON tbl_name FOR EACH ROW
    [ trigger_order ]
    trigger_body

trigger_order:
    { FOLLOWS | PRECEDES } other_trigger_name

DROP TRIGGER [ IF EXISTS ] [ schema_name . ] trigger_name
SHOW TRIGGERS [ { FROM | IN } db_name ] [ LIKE 'pattern' | WHERE ... ]
```

- MySQL 只支持 `FOR EACH ROW` 行级触发器；没有 `INSTEAD OF`、没有 DDL/LOGON 触发器、没有 `FOR EACH STATEMENT`。
- 同一表同一时机同一事件可多个触发器：8.0+ 支持 `FOLLOWS`/`PRECEDES` 指定顺序。
- 触发器内可用 `NEW.col`（INSERT/UPDATE 可改）、`OLD.col`（UPDATE/DELETE 可读），不能用 `NEW`/`OLD` 作为整体表引用；不可修改触发该触发器的表（防递归）；不能使用动态 SQL (`PREPARE`)、不能显式事务语句。
- 权限：需 `TRIGGER` 权限；`log_bin_trust_function_creators` 影响创建。
- 触发器体单条语句可不用 `BEGIN...END`；多条需 `DELIMITER` + `BEGIN...END`。
- 创建触发器时 `CREATE TRIGGER` 目前不支持 `OR REPLACE`（需先 `DROP TRIGGER`）；MariaDB 支持 `CREATE OR REPLACE TRIGGER`。

### 5.8 事件（Event Scheduler）

```sql
CREATE [ DEFINER = ... ] EVENT [ IF NOT EXISTS ] event_name
    ON SCHEDULE schedule
    [ ON COMPLETION [ NOT ] PRESERVE ]
    [ ENABLE | DISABLE | DISABLE ON REPLICA ]
    [ COMMENT 'string' ]
    DO event_body

schedule:
    AT timestamp [ + INTERVAL interval ] ...
  | EVERY interval
      [ STARTS timestamp [ + INTERVAL interval ] ... ]
      [ ENDS timestamp [ + INTERVAL interval ] ... ]

interval:
    quantity { YEAR | QUARTER | MONTH | WEEK | DAY | HOUR | MINUTE | SECOND
             | YEAR_MONTH | DAY_HOUR | DAY_MINUTE | DAY_SECOND
             | HOUR_MINUTE | HOUR_SECOND | MINUTE_SECOND | MICROSECOND }

ALTER EVENT ... [ ON SCHEDULE ... ] [ ON COMPLETION ... ] [ ENABLE|DISABLE ] [ COMMENT ] [ DO ... ]
DROP EVENT [ IF EXISTS ] event_name
SHOW EVENTS [ FROM db ] [ LIKE | WHERE ]
```

### 5.9 用户、角色与权限

```sql
CREATE USER [ IF NOT EXISTS ] user [ auth_option ] [ , user ... ]
auth_option: {
    IDENTIFIED BY 'auth_string'
  | IDENTIFIED BY RANDOM PASSWORD
  | IDENTIFIED WITH auth_plugin [ BY 'auth_string' ]
  | IDENTIFIED WITH auth_plugin BY 'auth_string'
}
ALTER USER [ IF EXISTS ] user [ auth_option ] [ , user ... ]
    [ PASSWORD EXPIRE ... ] [ ACCOUNT { LOCK | UNLOCK } ]
DROP USER [ IF EXISTS ] user [ ,...n ]
RENAME USER old_user TO new_user [ ,...n ]
CREATE ROLE [ IF NOT EXISTS ] role [ ,...n ]
DROP ROLE [ IF EXISTS ] role [ ,...n ]
SET DEFAULT ROLE { NONE | ALL | role [ ,...n ] } TO user [ ,...n ]
SET ROLE { DEFAULT | NONE | ALL | ALL EXCEPT role [ ,...n ] | role [ ,...n ] }
SET PASSWORD [ FOR user ] = 'auth_string' | PASSWORD('...')

GRANT priv_type [ ( column_list ) ] [ ,...n ]
    ON [ object_type ] priv_level
    TO user [ ,...n ]
    [ WITH GRANT OPTION ]
    [ AS user [ WITH ROLE ... ] ]

REVOKE [ GRANT OPTION FOR ] priv_type [ ( column_list ) ] [ ,...n ]
    ON [ object_type ] priv_level
    FROM user [ ,...n ]
    [ CASCADE | RESTRICT ]

GRANT role [ ,...n ] TO user [ ,...n ] [ WITH ADMIN OPTION ]
REVOKE [ ADMIN OPTION FOR ] role [ ,...n ] FROM user [ ,...n ]

priv_level:
    * | *.* | db_name.* | db_name.tbl_name
  | tbl_name | db_name.routine_name

object_type:
    TABLE | FUNCTION | PROCEDURE
```

常用权限：`ALL [PRIVILEGES]`、`ALTER`、`ALTER ROUTINE`、`CREATE`、`CREATE ROUTINE`、`CREATE TEMPORARY TABLES`、`CREATE VIEW`、`DELETE`、`DROP`、`EVENT`、`EXECUTE`、`FILE`、`GRANT OPTION`、`INDEX`、`INSERT`、`LOCK TABLES`、`PROCESS`、`REFERENCES`、`RELOAD`、`REPLICATION CLIENT`、`REPLICATION SLAVE`、`SELECT`、`SHOW DATABASES`、`SHOW VIEW`、`SHUTDOWN`、`SUPER`、`TRIGGER`、`UPDATE`、`USAGE`（无权限占位）。`GRANT ... ON *.*` 全局；`ON db.*` 库级；`ON db.tbl` 表级；`ON TABLE db.tbl`；`ON FUNCTION/PROCEDURE db.routine`。

### 5.10 其他 DDL/管理

```sql
CREATE [ UNDO ] TABLESPACE tablespace_name [ ADD DATAFILE 'file' ] [ ENGINE [=] engine ]
ALTER TABLESPACE ... / DROP TABLESPACE ...
CREATE SPATIAL REFERENCE SYSTEM srid ... / DROP SPATIAL REFERENCE SYSTEM ...
CREATE SERVER server_name FOREIGN DATA WRAPPER ... OPTIONS (...)
CREATE LOGFILE GROUP ...
ALTER INSTANCE { ROTATE INNODB MASTER KEY | ROTATE BINLOG MASTER KEY | RELOAD TLS | DISABLE INNODB REDO_LOG }
```

---

## 6. 提示、注释与选项体系

| 语法 | 位置 | 含义 |
| --- | --- | --- |
| `/*+ hint ... */` | `SELECT`/`UPDATE`/`INSERT`/`DELETE`/`REPLACE` 关键字后 | 优化器提示 |
| `USE/FORCE/IGNORE INDEX [FOR ...] (...)` | 表名/别名后 | 索引提示（见 3.3） |
| `WITH ROLLUP` | `GROUP BY ...` 后 | 汇总行 |
| `WITH CHECK OPTION` / `WITH CASCADED\|LOCAL CHECK OPTION` | `CREATE/ALTER VIEW` 的 `AS select` 后 | 视图检查选项 |
| `WITH PARSER parser_name` | `FULLTEXT INDEX` 索引选项 | 全文解析器 |
| `WITH CONSISTENT SNAPSHOT` | `START TRANSACTION` | 一致快照 |
| `/*! ... */`、`/*!80000 ... */` | 任意位置 | 版本可执行注释 |
| `WITH RECURSIVE` | CTE 开头 | 递归 CTE |
| `ALGORITHM=...` / `LOCK=...` | `CREATE/ALTER/DROP INDEX`、`ALTER TABLE` 末尾 | 在线 DDL 算法/锁 |
| `WITH (...) ` MSSQL 表提示/索引选项 | **不是 MySQL 语法** | 不要提示 `WITH (NOLOCK)`、`WITH (ONLINE=ON)` |

### 6.1 索引提示

索引提示关键字为 `USE`、`IGNORE`、`FORCE`、`INDEX`、`KEY`、`FOR`、`JOIN`、`ORDER BY`、`GROUP BY`。注意 `USE` 在 MySQL 中既可作为独立语句 `USE db`，也可作为表引用后的索引提示首词。

### 6.2 常用优化器提示

常用优化器提示名：`MAX_EXECUTION_TIME`、`NO_MERGE`、`MERGE`、`SEMIJOIN`、`NO_SEMIJOIN`、`SUBQUERY`、`NO_SUBQUERY`、`BKA`、`NO_BKA`、`BNL`、`NO_BNL`、`HASH_JOIN`、`NO_HASH_JOIN`、`JOIN_ORDER`、`JOIN_PREFIX`、`JOIN_SUFFIX`、`INDEX_MERGE`、`NO_INDEX_MERGE`、`NO_ICP`、`NO_RANGE_OPTIMIZATION`、`SKIP_SCAN`、`NO_SKIP_SCAN`、`RESOURCE_GROUP`、`SET_VAR`、`QB_NAME`、`GROUP_INDEX`、`ORDER_INDEX`、`JOIN_INDEX`、`INDEX`、`NO_INDEX`、`NO_PREFETCH`、`NO_DERIVED_CONDITION_PUSHDOWN`、`DERIVED_CONDITION_PUSHDOWN`。

---

## 7. 事务、锁与并发

```sql
START TRANSACTION [ transaction_characteristic [ ,...n ] ]
BEGIN [ WORK ]

transaction_characteristic: {
    WITH CONSISTENT SNAPSHOT
  | READ WRITE
  | READ ONLY
}

COMMIT [ WORK ] [ AND [ NO ] CHAIN ] [ [ NO ] RELEASE ]
ROLLBACK [ WORK ] [ AND [ NO ] CHAIN ] [ [ NO ] RELEASE ]
SAVEPOINT identifier
ROLLBACK [ WORK ] TO [ SAVEPOINT ] identifier
RELEASE SAVEPOINT identifier

SET [ SESSION | GLOBAL ] TRANSACTION
    { ISOLATION LEVEL { READ UNCOMMITTED | READ COMMITTED
                      | REPEATABLE READ | SERIALIZABLE }
    | READ WRITE | READ ONLY }
    [ , ...n ]

SET TRANSACTION ISOLATION LEVEL ...   -- 仅下一个事务

LOCK TABLES
    tbl_name [ [ AS ] alias ] { READ [ LOCAL ] | WRITE } [ ,...n ]
UNLOCK TABLES

XA { START | BEGIN } xid [ JOIN | RESUME ] [ , ... ]
XA END xid [ SUSPEND [ FOR MIGRATE ] ]
XA PREPARE xid
XA COMMIT xid [ ONE PHASE ]
XA ROLLBACK xid
XA RECOVER [ CONVERT XID ]
```

- 默认隔离级别 `REPEATABLE READ`；InnoDB 使用 MVCC；`SELECT ... FOR UPDATE`/`FOR SHARE` 加锁。
- `SET autocommit = 0/1`（会话）；`SET autocommit` 后未提交事务隐式开始。
- DDL 语句（`CREATE/ALTER/DROP/TRUNCATE/RENAME/...`）会**隐式提交**当前事务。
- `LOCK TABLES` 会隐式提交当前事务，且只允许 `SELECT`/`INSERT`/`UPDATE`/`DELETE`，写锁定表需别名访问。
- 死锁：InnoDB 自动回滚代价较小事务，返回错误 1213；`innodb_lock_wait_timeout`（默认 50 秒）。

---

## 8. `SET` 会话/系统变量

```sql
SET [ SESSION | GLOBAL | PERSIST | PERSIST_ONLY ] system_var_name = expr
SET @@[ SESSION. | GLOBAL. ]system_var_name = expr
SET @user_var_name = expr
SET @user_var_name := expr
SET NAMES charset_name [ COLLATE collation_name ]
SET CHARACTER SET charset_name
SET [ SESSION | GLOBAL ] TRANSACTION ISOLATION LEVEL ...
SET ROLE ...
SET PASSWORD ...
SET DEFAULT ROLE ...
SET RESOURCE GROUP ...
```

常用会话变量（可带 `ON`/`OFF` 或数值/枚举）：

- `autocommit`（`ON|OFF|0|1`）、`sql_mode`（`STRICT_TRANS_TABLES`、`ONLY_FULL_GROUP_BY`、`NO_ZERO_IN_DATE`、`NO_ZERO_DATE`、`ERROR_FOR_DIVISION_BY_ZERO`、`NO_ENGINE_SUBSTITUTION`、`ANSI_QUOTES` 等）、`sql_safe_updates`；
- `foreign_key_checks`、`unique_checks`、`sql_auto_is_null`、`sql_notes`、`sql_warnings`、`sql_quote_show_create`；
- `time_zone`、`timestamp`、`system_time_zone`、`lc_time_names`、`lctn_names`；
- `transaction_isolation`、`transaction_read_only`、`transaction_allow_batching`、`transaction_alloc_block_size`；
- `max_execution_time`（SELECT 毫秒）、`wait_timeout`、`interactive_timeout`、`lock_wait_timeout`、`innodb_lock_wait_timeout`；
- `optimizer_switch`（可含 `index_merge=on,engine_condition_pushdown=on,...`）、`optimizer_search_depth`、`optimizer_prune_level`；
- `character_set_client`、`character_set_connection`、`character_set_results`、`collation_connection`；
- `group_concat_max_len`、`cte_max_recursion_depth`（默认 1000）、`max_sp_recursion_depth`；
- `sql_log_bin`、`binlog_format`、`read_only`、`super_read_only`、`gtid_mode`、`enforce_gtid_consistency`；
- `profiling`、`profiling_history_size`、`slow_query_log`、`long_query_time`、`general_log`；
- `last_insert_id`、`identity`、`insert_id`、`rand_seed1`、`rand_seed2`；
- `default_storage_engine`、`default_week_format`、`div_precision_increment`、`explicit_defaults_for_timestamp`。

---

## 9. `SHOW` / `DESCRIBE` / `EXPLAIN` / 表维护

### 9.1 SHOW

```sql
SHOW { DATABASES | SCHEMAS }
    [ LIKE 'pattern' | WHERE expr ]
SHOW [ FULL ] TABLES [{ FROM | IN } db_name]
    [ LIKE 'pattern' | WHERE expr ]
SHOW [ EXTENDED ] [ FULL ] { COLUMNS | FIELDS }
    { FROM | IN } tbl_name [{ FROM | IN } db_name]
    [ LIKE 'pattern' | WHERE expr ]
SHOW CREATE { DATABASE | SCHEMA } db_name
SHOW CREATE TABLE tbl_name
SHOW CREATE VIEW view_name
SHOW CREATE { PROCEDURE | FUNCTION } sp_name
SHOW CREATE TRIGGER trigger_name
SHOW CREATE EVENT event_name
SHOW CREATE USER user
SHOW { INDEX | INDEXES | KEYS }
    { FROM | IN } tbl_name [{ FROM | IN } db_name]
    [ WHERE expr ]
SHOW TABLE STATUS [{ FROM | IN } db_name] [ LIKE | WHERE ]
SHOW [ GLOBAL | SESSION ] VARIABLES [ LIKE | WHERE ]
SHOW [ GLOBAL | SESSION ] STATUS [ LIKE | WHERE ]
SHOW PROCESSLIST | FULL PROCESSLIST
SHOW GRANTS [ FOR user [ USING role ] ]
SHOW TRIGGERS [{ FROM | IN } db_name] [ LIKE | WHERE ]
SHOW PROCEDURE STATUS [ LIKE | WHERE ]
SHOW FUNCTION STATUS [ LIKE | WHERE ]
SHOW EVENTS [{ FROM | IN } db_name] [ LIKE | WHERE ]
SHOW ENGINES
SHOW [ FULL ] { COLLATION | COLLATIONS } [ LIKE | WHERE ]
SHOW { CHARACTER SET | CHARSET } [ LIKE | WHERE ]
SHOW WARNINGS [ LIMIT [offset,] row_count ]
SHOW ERRORS [ LIMIT [offset,] row_count ]
SHOW PRIVILEGES
SHOW OPEN TABLES [{ FROM | IN } db_name] [ LIKE | WHERE ]
SHOW PROFILES / SHOW PROFILE ...
SHOW BINARY LOGS / SHOW BINLOG EVENTS / SHOW RELAYLOG EVENTS
SHOW REPLICA STATUS / SHOW REPLICAS
SHOW PLUGINS / SHOW ENGINE INNODB STATUS
SHOW BUDGET_SPILL / SHOW PROFILE ...
```

- `SHOW ... WHERE` 用列名（如 `Tables_in_db`、`Variable_name`、`Value`、`Table`、`Name`）。
- `SHOW CREATE TABLE` 是查看 DDL 定义的主要方式（而非 `\d`）。
- `DESCRIBE tbl_name [column_name | wild]` / `DESC tbl_name` 等价 `SHOW COLUMNS FROM tbl_name`（但 `DESC` 也是 `ORDER BY ... DESC` 关键字，按位置区分）。

### 9.2 EXPLAIN / EXPLAIN ANALYZE

```sql
{ EXPIRE | DESCRIBE | DESC } tbl_name [ col_name | wild ]
EXPLAIN [ FORMAT = { TRADITIONAL | JSON | TREE } ]
    { SELECT ... | TABLE ... | INSERT ... | REPLACE ... | UPDATE ... | DELETE ... }
EXPLAIN ANALYZE
    { SELECT ... | TABLE ... }   -- 8.0.18+（以官方版本文档为准：主要用于 SELECT/TABLE）
EXPLAIN FOR CONNECTION connection_id [ FORMAT = ... ]
```

- `EXPLAIN SELECT t.* FROM t WHERE ...`；`EXPLAIN FORMAT=JSON ...`；`EXPLAIN FORMAT=TREE ...`；`EXPLAIN ANALYZE ...` 实际执行并显示实际行数/耗时（8.0.18+，注意实际执行 SELECT，涉及耗时/副作用以版本官方文档为准）；`EXPLAIN UPDATE`/`DELETE` 展示使用的索引/计划但不执行。
- `EXPLAIN UPDATE`/`DELETE` 会展示使用的索引/计划但不执行（非 ANALYZE）。
- `DESCRIBE` 不带表时是 `EXPLAIN` 别名？MySQL `DESC tbl` 是表结构；`DESC SELECT` 是 `EXPLAIN` 兼容写法（`DESCRIBE SELECT ...`）。

### 9.3 表维护/工具

```sql
ANALYZE [ NO_WRITE_TO_BINLOG | LOCAL ] TABLE tbl_name [ ,...n ]
    [ PARTITION ( partition_names ) ]
CHECK TABLE tbl_name [ ,...n ] [ option ] ...
CHECKSUM TABLE tbl_name [ ,...n ] [ QUICK | EXTENDED ]
OPTIMIZE [ NO_WRITE_TO_BINLOG | LOCAL ] TABLE tbl_name [ ,...n ]
REPAIR [ NO_WRITE_TO_BINLOG | LOCAL ] TABLE tbl_name [ ,...n ] [ QUICK | EXTENDED | USE_FRM ]
FLUSH [ NO_WRITE_TO_BINLOG | LOCAL ] flush_option [ ,...n ]
KILL [ CONNECTION | QUERY ] processlist_id
RESET [ QUERY CACHE | MASTER | REPLICA | PERSIST persist_option ... ]
PURGE { BINARY | MASTER } LOGS { TO 'log_name' | BEFORE datetime_expr }
```

表维护 `option`：`FOR UPGRADE`、`QUICK`、`FAST`、`MEDIUM`、`EXTENDED`、`CHANGED`。
`FLUSH` 选项：`PRIVILEGES`、`TABLES`、`LOGS`、`BINARY LOGS`、`ENGINE LOGS`、`ERROR LOGS`、`GENERAL LOGS`、`SLOW LOGS`、`HOSTS`、`STATUS`、`USER_RESOURCES`、`RELAY LOGS`、`OPTIMIZER_COSTS`。

---

## 10. 表达式、运算符与常用函数

### 10.1 运算符优先级（高→低）

1. `INTERVAL`、`BINARY`、`COLLATE`、`!`
2. `-`（一元）、`~`
3. `^`
4. `*`、`/`、`DIV`、`%`、`MOD`
5. `-`、`+`
6. `<<`、`>>`
7. `&`
8. `|`
9. `= (比较)`、`<=>`、`>=`、`>`、`<=`、`<`、`<>`、`!=`、`IS`、`LIKE`、`REGEXP`、`IN`、`MEMBER OF`
10. `BETWEEN`、`CASE`
11. `NOT`
12. `AND`、`&&`
13. `XOR`
14. `OR`、`||`（`||` 为逻辑 OR，除非 `PIPES_AS_CONCAT`）
15. `:=`（赋值）
16. `,`（表达式列表）

### 10.2 常用函数分类

- 聚合：`COUNT([DISTINCT] expr | *)`、`SUM`、`AVG`、`MIN`、`MAX`、`GROUP_CONCAT([DISTINCT] expr [ORDER BY ...] [SEPARATOR 'str'])`、`STD`/`STDDEV`/`STDDEV_POP`/`STDDEV_SAMP`、`VARIANCE`/`VAR_POP`/`VAR_SAMP`、`BIT_AND`/`BIT_OR`/`BIT_XOR`、`JSON_ARRAYAGG`、`JSON_OBJECTAGG`。
- 窗口：`ROW_NUMBER()`、`RANK()`、`DENSE_RANK()`、`NTILE(n)`、`LAG(expr[, n[, default]])`、`LEAD(...)`、`FIRST_VALUE`、`LAST_VALUE`、`NTH_VALUE`、`CUME_DIST`、`PERCENT_RANK`、`PERCENTILE_CONT`/`PERCENTILE_DISC`（MariaDB）。语法：`fn() OVER ([window_name] [PARTITION BY ...] [ORDER BY ...] [frame_clause])`；帧：`ROWS|RANGE {BETWEEN frame_bound AND frame_bound | frame_start}`，`UNBOUNDED PRECEDING`、`n PRECEDING`、`CURRENT ROW`、`n FOLLOWING`、`UNBOUNDED FOLLOWING`。
- 字符串：`CONCAT`、`CONCAT_WS`、`SUBSTRING`/`SUBSTR`、`LEFT`、`RIGHT`、`LENGTH`/`CHAR_LENGTH`、`UPPER`/`LOWER`、`TRIM`/`LTRIM`/`RTRIM`、`REPLACE`、`LOCATE`、`INSTR`、`LPAD`/`RPAD`、`REPEAT`、`REVERSE`、`FORMAT`、`REGEXP_LIKE`/`REGEXP_REPLACE`/`REGEXP_SUBSTR`/`REGEXP_INSTR`、`FIND_IN_SET`、`FIELD`、`ELT`、`QUOTE`。
- 日期时间：`NOW()`、`CURDATE()`、`CURTIME()`、`CURRENT_TIMESTAMP`、`DATE_ADD`/`ADDDATE`、`DATE_SUB`/`SUBDATE`、`DATEDIFF`、`TIMESTAMPDIFF`、`TIMESTAMPADD`、`DATE_FORMAT`、`STR_TO_DATE`、`UNIX_TIMESTAMP`、`FROM_UNIXTIME`、`YEAR`/`MONTH`/`DAY`/`HOUR`/`MINUTE`/`SECOND`、`EXTRACT(unit FROM date)`、`LAST_DAY`、`MAKEDATE`。
- 数学：`ABS`、`CEIL`/`CEILING`、`FLOOR`、`ROUND`、`TRUNCATE`、`MOD`、`POW`/`POWER`、`SQRT`、`RAND`、`SIGN`、`LOG`/`LOG10`/`LN`、`EXP`、`PI`。
- 条件/控制：`IF(expr, a, b)`、`IFNULL(a, b)`、`NULLIF(a, b)`、`COALESCE(...)`、`CASE WHEN ... THEN ... ELSE ... END`。
- 类型转换：`CAST(expr AS type)`、`CONVERT(expr, type)`、`CONVERT(expr USING charset)`、`BINARY expr`。
- JSON：`JSON_EXTRACT`、`->`/`->>`、`JSON_UNQUOTE`、`JSON_OBJECT`、`JSON_ARRAY`、`JSON_CONTAINS`、`JSON_CONTAINS_PATH`、`JSON_KEYS`、`JSON_LENGTH`、`JSON_SET`、`JSON_INSERT`、`JSON_REPLACE`、`JSON_REMOVE`、`JSON_TYPE`、`JSON_VALID`、`JSON_SEARCH`、`JSON_TABLE`。
- 系统/信息：`DATABASE()`、`SCHEMA()`、`USER()`、`CURRENT_USER()`、`VERSION()`、`CONNECTION_ID()`、`LAST_INSERT_ID()`、`ROW_COUNT()`、`FOUND_ROWS()`、`BENCHMARK()`、`SLEEP()`、`GET_LOCK()`、`RELEASE_LOCK()`、`UUID()`、`MD5()`、`SHA1()`、`SHA2()`、`AES_ENCRYPT()`、`AES_DECRYPT()`。
- 空间：`ST_GeomFromText`、`ST_AsText`、`ST_Distance`、`ST_Contains`、`ST_Within`、`ST_Intersects`、`ST_Buffer`、`POINT(x,y)`、`MBRContains` 等。

---

## 11. 存储程序内部专用语句（MySQL 与 T-SQL 差异大）

- 没有 `IF EXISTS (...)` 语法（表/库 DDL 用 `IF EXISTS` 修饰，但流程控制用 `IF condition THEN`，判断表存在用 `SELECT ... FROM information_schema.TABLES` 或 `IF (SELECT COUNT(*)...) > 0 THEN`）。
- 没有 `TRY...CATCH`；用 `DECLARE ... HANDLER FOR SQLEXCEPTION` + `GET DIAGNOSTICS` / `SIGNAL` / `RESIGNAL`。
- 字符串拼接用 `CONCAT()`（`||` 默认逻辑 OR；`PIPES_AS_CONCAT` 模式下为拼接）；`+` 是数值加法（非拼接）。
- 标识符用反引号或默认双引号需 `ANSI_QUOTES`；字符串用单引号/双引号（非 `ANSI_QUOTES`）。
- 不等于：`<>` 或 `!=`；`<=>` 为空值安全相等（`NULL <=> NULL` 为 1）。
- `NULL` 与任何值比较返回 `NULL`（包括 `NULL = NULL`），用 `IS NULL`/`IS NOT NULL`/`<=>`。
- `LIMIT` 可用于 `SELECT`/`UPDATE`/`DELETE`；`OFFSET` 不能单独使用（必须与 `LIMIT`）。
- 临时表：`CREATE TEMPORARY TABLE`；会话结束自动删除；同会话可同名覆盖但需先 `DROP TEMPORARY TABLE IF EXISTS`。
- 变量赋值：`SET @x = expr` 或 `SET @x := expr`；存储程序内局部变量直接 `SET x = expr` 或 `SELECT ... INTO x`。
- `DELIMITER` 不是服务端语法，是 mysql 客户端指令；解析/执行脚本时需按客户端规则处理。
- 注释 `#` 是 MySQL 行注释，不是临时表前缀（`#tmp` 非法）。

---

## 12. MariaDB 与 MySQL 的主要语法差异（`MariaDb` 方言）

| 特性 | MySQL 8.x | MariaDB 10.x/11.x |
| --- | --- | --- |
| `RETURNING` | 不支持 | `INSERT ... RETURNING`、`REPLACE ... RETURNING`、`DELETE ... RETURNING`（10.5+） |
| 序列 | 不支持 `CREATE SEQUENCE`（用 AUTO_INCREMENT） | `CREATE SEQUENCE`、`NEXT VALUE FOR seq`、`PREVIOUS VALUE FOR`、`SETVAL()`；`CREATE TABLE ... AUTO_INCREMENT` 也支持 |
| 存储过程 `CREATE OR REPLACE` | 不支持（需先 `DROP`） | 支持 `CREATE OR REPLACE PROCEDURE/FUNCTION/TRIGGER/VIEW` |
| `CREATE OR REPLACE TABLE` | 不支持（`CREATE OR REPLACE` 仅视图） | 支持 `CREATE OR REPLACE TABLE` |
| 存储过程参数默认值 | 不支持 | 支持 `IN p INT DEFAULT 0` |
| `FOR` 循环 | 不支持（用 `WHILE`/`LOOP`） | 支持 `FOR var IN range DO ... END FOR`（存储程序/匿名块） |
| 匿名块 | 8.0.19+ 支持 `BEGIN NOT ATOMIC ... END`？较新版本有限支持；`DO`/单独语句可用 | 支持 `BEGIN NOT ATOMIC ... END`（10.1+） |
| 窗口函数/CTE | 8.0+ | 10.2+（窗口）、10.2+（CTE，`WITH RECURSIVE`） |
| `INTERSECT` / `EXCEPT` | 8.0.31+ | 10.3+ |
| `JSON_TABLE` | 8.0+ | 10.6+（部分） |
| `VALUES` 表值构造器 / `TABLE` 语句 | 8.0.19+ | `VALUES` 表构造器 10.3+；`TABLE` 语句较新版本 |
| `CHECK` 约束 | 8.0.16+ 强制执行 | 10.2+ 强制执行 |
| 不可见索引 | `VISIBLE`/`INVISIBLE`（索引选项/`ALTER INDEX`） | 10.6+ 支持 `IGNORED`/`NOT IGNORED`；也支持 `VISIBLE`/`INVISIBLE` |
| 索引 `DESC` | 8.0 起可使用降序索引 | 10.8+ 支持降序索引（更早版本解析但忽略） |
| `SEQUENCE`/`SYSTEM VERSIONED TABLES` | 无系统版本表；时态表无 | MariaDB 支持 `WITH SYSTEM VERSIONING` |
| 优化器提示 | `/*+ ... */` 完整支持 | 部分支持/不同提示集 |
| 权限 `GRANT` 角色默认 | `SET DEFAULT ROLE`；8.0 角色默认不激活 | 10.0.5+ 角色；默认角色语义略有差异 |
| `SHOW`/`EXPLAIN` | `EXPLAIN ANALYZE` 8.0.18+ | `ANALYZE FORMAT=JSON SELECT`；`EXPLAIN FORMAT=JSON` |
| `SQL_CALC_FOUND_ROWS` | 8.0.17+ 弃用 | 仍支持 |
| 存储引擎 | InnoDB 默认；MyISAM 等；`SEQUENCE` 引擎 | InnoDB 默认；Aria、ColumnStore、Spider 等 |
| `AUTO_INCREMENT` 起始/步长 | `auto_increment_increment`/`offset` 会话变量 | 同样支持；`information_schema` 列定义略有差异 |
| `STRAIGHT_JOIN`/索引提示 | 支持 | 支持；额外 `IGNORED` 索引语法 |

---

## 13. 参考来源

- MySQL 8.0/8.4 Reference Manual（dev.mysql.com/doc/refman/8.0/en/ 与 8.4/en/）：`SELECT`、`WITH`、`JOIN`、`Index Hints`、`Optimizer Hints`、`INSERT`、`UPDATE`、`DELETE`、`LOAD DATA`、`CREATE TABLE`、`ALTER TABLE`、`CREATE INDEX`、`DROP INDEX`、`CREATE VIEW`、`CREATE PROCEDURE`、`CREATE FUNCTION`、`CREATE TRIGGER`、`CREATE EVENT`、`GRANT`、`REVOKE`、`SET`、`SHOW`、`EXPLAIN`、`Transaction Statements`、`Locking Statements`、`Data Types`、`Functions and Operators`。
- MariaDB Knowledge Base：`RETURNING`、`SEQUENCE`、`CREATE OR REPLACE`、`FOR` 循环、`IGNORED` 索引等条目。
