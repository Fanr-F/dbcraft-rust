# SQL 补全测试用例计划（MySQL / MSSQL）

> 目的：根据 `prd/MySQL_SYNTAX.md` 与 `prd/MSSQL_SYNTAX.md` 整理一批 SQL 补全测试，覆盖两份语法文档中现有测试尚未覆盖的语句形态、子句位置与光标边界。
> 约定：除非特别说明，测试光标都位于 SQL 末尾（即最后一个空格之后）；`assert_has` 表示补全列表必须包含该项，`assert_absent` 表示不得包含，`assert_empty` 表示补全列表为空。
> 实现位置：
> - MySQL：`crates/dbcraft-sql/tests/mysql_syntax_sweep.rs`
> - MSSQL：`crates/dbcraft-sql/tests/mssql_syntax_sweep.rs`
>
> 说明：本轮测试分两类：
> 1. **回归覆盖用例**：当前实现已满足文档语义，用于防止后续改动回退；
> 2. **已知缺口用例**（`#[ignore]`）：按语法文档应当给出对应补全，但当前实现尚未满足，修复后去掉 `#[ignore]` 即可转为回归用例。

---

## 0. 测试元数据夹具

### 0.1 MySQL 夹具

- 表 `app.users(id int, name varchar(100), email varchar(200), addtime datetime, status varchar(20))`
  - 索引：`PRIMARY(id)`、`idx_users_email(email)`
  - 触发器：`trg_users_ai`；约束：`PRIMARY`、`fk_users_orders`、`chk_users_name`
  - 分区：`p0`、`p1`、`p_future`
- 表 `app.orders(id int, user_id int, amount decimal(10,2), created_at datetime)`
  - 索引：`PRIMARY(id)`、`idx_orders_user(user_id)`；分区：`p_2024`、`p_2025`
- 视图：`app.v_users`
- 例程：`sp_rebuild`（PROCEDURE）、`fn_total`（FUNCTION）
- 事件：`ev_cleanup`、`ev_archive`（库 `app`）、`ev_shop_rollup`（库 `shop`）
- 用户：`'alice'@'%'`、`'root'@'localhost'`
- 角色：`'report_reader'@'%'`、`'admin_role'@'%'`
- 表空间：`ts_users`、`ts_archive`；服务器：`srv_remote`；日志文件组：`lg_users`
- 库：`app`（当前）、`shop`

### 0.2 MSSQL 夹具

- 表 `app.dbo.users(id INT, name NVARCHAR(100), email NVARCHAR(200))`
  - 索引：`PK_users(id)`、`IX_users_email(email)`
  - 触发器：`trg_users_audit`；约束：`PK_users`、`FK_users_orders`
- 表 `app.dbo.orders(id INT, user_id INT, amount DECIMAL(10,2))`
- 视图：`app.dbo.v_users`
- 例程：`app.dbo.sp_test`（PROCEDURE）
- 库：`app`（当前）；架构：`dbo`（当前）

---

## 1. MySQL 测试用例

### 1.1 查询、表达式与连接（对应 MySQL_SYNTAX.md 第 3 节）

| ID | 语法位置 | 输入 SQL（光标末尾） | 期望 |
| --- | --- | --- | --- |
| MY-Q01 | 3.1 字符串转义 | `SELECT * FROM users WHERE name = 'it''s' AND ` | 包含 `id`、`name`、`addtime` |
| MY-Q02 | 3.1 WITH RECURSIVE | `WITH RECURSIVE cte AS (SELECT id FROM users UNION ALL SELECT ` | 包含 `id`、`name`、`addtime` |
| MY-Q03 | 3.2 STRAIGHT_JOIN | `SELECT * FROM users u STRAIGHT_JOIN orders o ON ` | 包含 `id`、`addtime`、`name` |
| MY-Q04 | 3.2 NATURAL RIGHT JOIN | `SELECT * FROM users NATURAL RIGHT ` | 包含 `OUTER`、`JOIN` |
| MY-Q04b | 3.2 NATURAL RIGHT OUTER | `SELECT * FROM users NATURAL RIGHT OUTER ` | 包含 `JOIN` |
| MY-Q05 | 3.1 GROUP BY WITH ROLLUP 后续 | `SELECT * FROM users GROUP BY id WITH ROLLUP ` | 包含 `ORDER BY`、`LIMIT`、`WINDOW` |
| MY-Q06 | 3.1 ORDER BY DESC 后续 | `SELECT * FROM users ORDER BY id DESC ` | 包含 `LIMIT`、`FOR UPDATE` |
| MY-Q07 | 3.1 FOR SHARE SKIP LOCKED | `SELECT * FROM users FOR SHARE SKIP ` | 仅包含/包含 `LOCKED` |
| MY-Q08 | 3.1 BETWEEN | `SELECT * FROM users WHERE id BETWEEN 1 ` | 包含 `AND`，不含 `OR` 作为唯一连接词（至少有 `AND`） |
| MY-Q09 | 3.2 RIGHT OUTER JOIN | `SELECT * FROM users RIGHT OUTER JOIN orders ` | 包含 `ON`、`USING` |
| MY-Q10 | 3.2 CROSS JOIN 后续 | `SELECT * FROM users CROSS JOIN orders ` | 包含 `WHERE`、`JOIN`、`ORDER BY` |
| MY-Q11 | 3.3 IGNORE INDEX FOR GROUP BY | `SELECT * FROM users IGNORE INDEX FOR GROUP BY (` | 包含 `PRIMARY`、`idx_users_email` |
| MY-Q12 | 3.3 FORCE KEY FOR JOIN | `SELECT * FROM users FORCE KEY FOR JOIN (` | 包含 `PRIMARY`、`idx_users_email` |
| MY-Q13 | 3.4 优化器提示 JOIN_PREFIX | `SELECT /*+ JOIN_PREFIX(` | 包含 `users`、`orders` |
| MY-Q14 | 3.4 优化器提示 SEMIJOIN | `SELECT /*+ SEMIJOIN(@qb1 ` | 包含 `MATERIALIZATION`、`DUPSWEEDOUT`、`FIRSTMATCH` |
| MY-Q15 | 3.5 JSON_TABLE 列定义 | `SELECT * FROM JSON_TABLE(profile, '$.items[*]' COLUMNS (item_id INT ` | 包含 `PATH`、`DEFAULT`、`NESTED` |
| MY-Q16 | 3.1 命名窗口 PARTITION BY | `SELECT * FROM users WINDOW w AS (PARTITION BY ` | 包含 `id`、`status` |
| MY-Q17 | 3.1 窗口帧 | `SELECT * FROM users WINDOW w AS (ORDER BY id ROWS ` | 包含 `BETWEEN`、`UNBOUNDED PRECEDING`、`CURRENT ROW` |
| MY-Q18 | 3.1 WINDOW RANGE | `SELECT * FROM users WINDOW w AS (RANGE ` | 包含 `BETWEEN`、`UNBOUNDED PRECEDING`、`CURRENT ROW` |
| MY-Q19 | 3.1 GROUP BY ASC 后续 | `SELECT * FROM users GROUP BY id ASC, ` | 包含 `id`、`status` |

### 1.2 DML（对应第 4 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MY-D01 | 4.1 INSERT LOW_PRIORITY | `INSERT LOW_PRIORITY INTO users ` | 包含 `(`、`VALUES`、`VALUE`、`SET`、`SELECT` |
| MY-D02 | 4.1 INSERT DELAYED | `INSERT DELAYED INTO users (` | 包含 `id`、`name`、`email` |
| MY-D03 | 4.1 VALUE 单数 | `INSERT INTO users VALUE (` | 包含 `NOW`、`CONCAT` |
| MY-D04 | 4.1 DEFAULT 值后 | `INSERT INTO users (id) VALUES (DEFAULT) ` | 包含 `ON DUPLICATE KEY UPDATE` |
| MY-D05 | 4.1 AS row_alias 后更新 | `INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE ` | 包含 `id`、`name`、`email` |
| MY-D06 | 4.1 INSERT ... TABLE | `INSERT INTO users (id) TABLE ` | 包含 `orders`、`v_users` |
| MY-D07 | 4.2 REPLACE LOW_PRIORITY | `REPLACE LOW_PRIORITY INTO users (` | 包含 `id`、`name`、`email` |
| MY-D08 | 4.2 REPLACE SET | `REPLACE INTO users SET ` | 包含 `id`、`name`、`status` |
| MY-D09 | 4.3 UPDATE 复合赋值 | `UPDATE users SET id += ` | 包含 `NOW`、`CONCAT`、`name` |
| MY-D10 | 4.3 UPDATE 多表 LEFT JOIN | `UPDATE users u LEFT JOIN orders o ` | 包含 `ON`、`USING` |
| MY-D11 | 4.3 UPDATE 限定列 | `UPDATE users JOIN orders ON users.id = orders.user_id SET users.` | 仅/包含 `id`、`name`、`email`、`addtime` |
| MY-D12 | 4.4 DELETE QUICK IGNORE | `DELETE QUICK IGNORE FROM users WHERE ` | 包含 `id`、`email`、`status` |
| MY-D13 | 4.4 DELETE 多表 | `DELETE users.* FROM users JOIN orders ON users.id = orders.user_id WHERE ` | 包含 `id`、`email`、`amount`、`user_id` |
| MY-D14 | 4.4 DELETE PARTITION | `DELETE FROM users PARTITION (p0) WHERE ` | 包含 `id`、`email` |
| MY-D15 | 4.4 DELETE LIMIT 后 | `DELETE FROM users WHERE id = 1 LIMIT 5 ` | 为空 |
| MY-D16 | 4.5 LOAD DATA LOCAL + REPLACE + COLUMNS | `LOAD DATA LOCAL INFILE 'x' REPLACE INTO TABLE users COLUMNS ` | 包含 `TERMINATED BY`、`ENCLOSED BY`、`ESCAPED BY` |
| MY-D17 | 4.5 OPTIONALLY ENCLOSED | `LOAD DATA INFILE 'x' INTO TABLE users FIELDS TERMINATED BY ',' OPTIONALLY ` | 仅/包含 `ENCLOSED` |
| MY-D18 | 4.5 LINES STARTING BY 后 | `LOAD DATA INFILE 'x' INTO TABLE users LINES STARTING BY 'x' ` | 包含 `TERMINATED BY`、`LINES`、`IGNORE`、`SET` |
| MY-D19 | 4.5 IGNORE n LINES 后列名 | `LOAD DATA INFILE 'x' INTO TABLE users LINES TERMINATED BY '\n' IGNORE 1 LINES (` | 包含 `id`、`name`、`email` |
| MY-D20 | 4.5 LOAD XML 列名 | `LOAD XML INFILE 'x' INTO TABLE users (` | 包含 `id`、`name`、`email` |
| MY-D21 | 4.5 LOAD XML SET | `LOAD XML INFILE 'x' INTO TABLE users SET ` | 包含 `id`、`name`、`email` |
| MY-D22 | 4.6 DO | `DO ` | 包含 `NOW`、`CONCAT`、`ABS` |
| MY-D23 | 4.6 HANDLER LIMIT 后 | `HANDLER users READ idx_users_email FIRST LIMIT 1 ` | 为空 |

### 1.3 DDL（对应第 5 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MY-C01 | 5.1 ALTER DATABASE 选项 | `ALTER DATABASE app ` | 包含 `CHARACTER SET`、`COLLATE`、`ENCRYPTION`、`READ ONLY` |
| MY-C02 | 5.1 ALTER DATABASE READ ONLY | `ALTER DATABASE app READ ONLY = ` | 仅/包含 `DEFAULT`、`0`、`1` |
| MY-C03 | 5.1 USE | `USE ` | 包含 `app`、`shop` |
| MY-C04 | 5.2 CREATE TEMPORARY TABLE | `CREATE TEMPORARY TABLE users (` | 包含 `PRIMARY`、`UNIQUE`、`FOREIGN`、`INDEX` |
| MY-C05 | 5.2 CREATE TABLE IF NOT EXISTS | `CREATE TABLE IF NOT EXISTS users (` | 包含 `PRIMARY`、`CHECK`、`CONSTRAINT` |
| MY-C06 | 5.2 列 COLUMN_FORMAT | `CREATE TABLE users (id INT COLUMN_FORMAT ` | 仅/包含 `FIXED`、`DYNAMIC`、`DEFAULT` |
| MY-C07 | 5.2 列 STORAGE | `CREATE TABLE users (id INT STORAGE ` | 仅/包含 `DISK`、`MEMORY` |
| MY-C08 | 5.2 CHECK NOT ENFORCED | `CREATE TABLE users (id INT CHECK (id > 0) NOT ` | 仅/包含 `ENFORCED` |
| MY-C09 | 5.2 列级 REFERENCES ON DELETE | `CREATE TABLE users (id INT REFERENCES orders (id) ON DELETE ` | 包含 `RESTRICT`、`CASCADE`、`SET NULL`、`NO ACTION`、`SET DEFAULT` |
| MY-C10 | 5.2 生成列 GENERATED ALWAYS | `CREATE TABLE users (id INT GENERATED ALWAYS ` | 仅/包含 `AS` |
| MY-C11 | 5.2 生成列 STORED 后 | `CREATE TABLE users (id INT GENERATED ALWAYS AS (id + 1) STORED ` | 包含 `NOT`、`DEFAULT`、`UNIQUE`、`COMMENT` |
| MY-C12 | 5.2 CONSTRAINT UNIQUE 列名 | `CREATE TABLE users (id INT, CONSTRAINT uk UNIQUE (` | 包含 `id` |
| MY-C13 | 5.2 FULLTEXT INDEX 列名 | `CREATE TABLE users (id INT, FULLTEXT INDEX ft (` | 包含 `id` |
| MY-C14 | 5.2 SPATIAL INDEX 列名 | `CREATE TABLE users (id INT, SPATIAL INDEX sp (` | 包含 `id` |
| MY-C15 | 5.2 INDEX USING | `CREATE TABLE users (id INT, INDEX idx (id) USING ` | 仅/包含 `BTREE`、`HASH` |
| MY-C16 | 5.2 ENCRYPTION 表选项 | `CREATE TABLE users (id INT) ENCRYPTION = ` | 包含 `'Y'`、`'N'` |
| MY-C17 | 5.2 ROW_FORMAT 表选项 | `CREATE TABLE users (id INT) ROW_FORMAT = ` | 包含 `DEFAULT`、`DYNAMIC`、`FIXED`、`COMPRESSED`、`REDUNDANT`、`COMPACT` |
| MY-C18 | 5.2 STATS_AUTO_RECALC | `CREATE TABLE users (id INT) STATS_AUTO_RECALC = ` | 包含 `DEFAULT`、`0`、`1` |
| MY-C19 | 5.2 LIST COLUMNS 分区 | `CREATE TABLE users (id INT) PARTITION BY LIST COLUMNS (` | 包含 `id` |
| MY-C20 | 5.2 LINEAR HASH 分区 | `CREATE TABLE users (id INT) PARTITION BY LINEAR HASH (` | 包含 `id`、`ABS` |
| MY-C21 | 5.2 VALUES LESS THAN MAXVALUE 后 | `CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN MAXVALUE ` | 包含 `VALUES`、`ENGINE`、`COMMENT`、`MAX_ROWS`、`TABLESPACE` |
| MY-C22 | 5.3 ADD CONSTRAINT | `ALTER TABLE users ADD CONSTRAINT ` | 包含 `PRIMARY KEY`、`UNIQUE`、`FOREIGN KEY`、`CHECK` |
| MY-C23 | 5.3 ADD UNIQUE INDEX 列 | `ALTER TABLE users ADD UNIQUE INDEX uk (` | 包含 `id`、`email` |
| MY-C24 | 5.3 ADD FULLTEXT KEY 列 | `ALTER TABLE users ADD FULLTEXT KEY ft (` | 包含 `id`、`email` |
| MY-C25 | 5.3 ADD SPATIAL INDEX 列 | `ALTER TABLE users ADD SPATIAL INDEX sp (` | 包含 `id`、`email` |
| MY-C26 | 5.3 ADD PRIMARY KEY 列 | `ALTER TABLE users ADD PRIMARY KEY (` | 包含 `id`、`email` |
| MY-C27 | 5.3 ADD COLUMN AFTER | `ALTER TABLE users ADD COLUMN age INT AFTER ` | 包含 `id`、`name`、`email` |
| MY-C28 | 5.3 CHANGE COLUMN 定义 | `ALTER TABLE users CHANGE COLUMN name new_name ` | 包含 `NOT`、`DEFAULT`、`FIRST`、`AFTER` |
| MY-C29 | 5.3 MODIFY COLUMN 定义 | `ALTER TABLE users MODIFY COLUMN name VARCHAR(100) ` | 包含 `NOT`、`DEFAULT`、`COMMENT`、`COLLATE` |
| MY-C30 | 5.3 RENAME COLUMN TO | `ALTER TABLE users RENAME COLUMN name ` | 仅/包含 `TO` |
| MY-C31 | 5.3 RENAME INDEX TO | `ALTER TABLE users RENAME INDEX idx_users_email ` | 仅/包含 `TO` |
| MY-C32 | 5.3 RENAME 新名 | `ALTER TABLE users RENAME COLUMN name TO ` | 为空 |
| MY-C33 | 5.3 ADD CHECK 后 | `ALTER TABLE users ADD CONSTRAINT chk CHECK (id > 0) ` | 包含 `ENFORCED`、`NOT ENFORCED` |
| MY-C34 | 5.3 DROP CHECK | `ALTER TABLE users DROP CHECK ` | 包含 `chk_users_name` |
| MY-C35 | 5.3 ALTER INDEX 可见性 | `ALTER TABLE users ALTER INDEX idx_users_email ` | 仅/包含 `VISIBLE`、`INVISIBLE` |
| MY-C36 | 5.3 ALTER CHECK | `ALTER TABLE users ALTER CHECK chk ` | 包含 `ENFORCED`、`NOT ENFORCED` |
| MY-C37 | 5.3 ENABLE KEYS | `ALTER TABLE users ENABLE ` | 仅/包含 `KEYS` |
| MY-C38 | 5.3 DISABLE KEYS | `ALTER TABLE users DISABLE ` | 仅/包含 `KEYS` |
| MY-C39 | 5.3 DISCARD TABLESPACE | `ALTER TABLE users DISCARD ` | 仅/包含 `TABLESPACE` |
| MY-C40 | 5.3 IMPORT TABLESPACE | `ALTER TABLE users IMPORT ` | 仅/包含 `TABLESPACE` |
| MY-C41 | 5.3 REBUILD PARTITION | `ALTER TABLE users REBUILD PARTITION ` | 包含 `ALL`、`p0`、`p1` |
| MY-C42 | 5.3 REPAIR PARTITION | `ALTER TABLE users REPAIR PARTITION ` | 包含 `ALL`、`p0`、`p1` |
| MY-C43 | 5.3 OPTIMIZE PARTITION | `ALTER TABLE users OPTIMIZE PARTITION ` | 包含 `ALL`、`p0`、`p1` |
| MY-C44 | 5.3 CHECK PARTITION | `ALTER TABLE users CHECK PARTITION ` | 包含 `ALL`、`p0`、`p1` |
| MY-C45 | 5.3 DROP PRIMARY KEY 后续操作 | `ALTER TABLE users DROP PRIMARY KEY ` | 包含 `ADD`、`ALTER`、`MODIFY`、`DROP` |
| MY-C46 | 5.3 DROP FOREIGN KEY 后续操作 | `ALTER TABLE users DROP FOREIGN KEY fk_users_orders ` | 包含 `ADD`、`DROP`、`MODIFY` |
| MY-C47 | 5.4 KEY_BLOCK_SIZE | `CREATE INDEX ix ON users (id) KEY_BLOCK_SIZE ` | 仅/包含 `=` |
| MY-C48 | 5.4 USING BTREE 后索引选项 | `CREATE INDEX ix ON users (id) USING BTREE ` | 包含 `KEY_BLOCK_SIZE`、`COMMENT`、`VISIBLE`、`ALGORITHM`、`LOCK` |
| MY-C49 | 5.4 SECONDARY_ENGINE_ATTRIBUTE | `CREATE INDEX ix ON users (id) SECONDARY_ENGINE_ATTRIBUTE ` | 仅/包含 `=` |
| MY-C50 | 5.4 ENGINE_ATTRIBUTE | `CREATE INDEX ix ON users (id) ENGINE_ATTRIBUTE ` | 仅/包含 `=` |
| MY-C51 | 5.4 FULLTEXT INDEX 列 | `CREATE FULLTEXT INDEX ft ON users (` | 包含 `name`、`email` |
| MY-C52 | 5.4 多列索引后续列 | `CREATE UNIQUE INDEX ix ON users (email ASC, ` | 包含 `id`、`name`、`email` |
| MY-C53 | 5.4 前缀长度索引排序 | `CREATE INDEX ix ON users (name(10) ` | 仅/包含 `ASC`、`DESC` |
| MY-C54 | 5.4 函数索引表达式 | `CREATE INDEX ix ON users ((` | 包含 `NOW`、`LOWER`、`ABS` |
| MY-C55 | 5.4 ALGORITHM 后 LOCK | `CREATE INDEX ix ON users (id) ALGORITHM = INPLACE ` | 包含 `LOCK` |
| MY-C56 | 5.4 DROP INDEX ALGORITHM 后 | `DROP INDEX idx_users_email ON users ALGORITHM = INPLACE ` | 包含 `LOCK` |
| MY-C57 | 5.5 视图列清单 | `CREATE VIEW v (a, b) ` | 仅/包含 `AS` |

### 1.4 存储程序、事件、权限与管理（对应第 5.6–5.10、7、8、9 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MY-P01 | 5.6 NOT DETERMINISTIC | `CREATE PROCEDURE p () NOT ` | 仅/包含 `DETERMINISTIC` |
| MY-P02 | 5.6 CONTAINS SQL | `CREATE PROCEDURE p () CONTAINS ` | 仅/包含 `SQL` |
| MY-P03 | 5.6 READS SQL DATA | `CREATE PROCEDURE p () READS ` | 仅/包含 `SQL` |
| MY-P04 | 5.6 MODIFIES SQL DATA | `CREATE PROCEDURE p () MODIFIES ` | 仅/包含 `SQL` |
| MY-P05 | 5.6 SQL SECURITY | `CREATE FUNCTION f() RETURNS INT SQL SECURITY ` | 包含 `DEFINER`、`INVOKER` |
| MY-P06 | 5.6 ALTER FUNCTION | `ALTER FUNCTION fn_total ` | 包含 `COMMENT`、`LANGUAGE`、`DETERMINISTIC`、`SQL SECURITY` |
| MY-P07 | 5.6 ALTER PROCEDURE | `ALTER PROCEDURE sp_rebuild COMMENT 'x' ` | 包含 `COMMENT`、`LANGUAGE`、`DETERMINISTIC` |
| MY-P08 | 5.6 DROP FUNCTION IF EXISTS | `DROP FUNCTION IF EXISTS ` | 包含 `fn_total` |
| MY-P09 | 9.1 SHOW FUNCTION STATUS | `SHOW FUNCTION STATUS ` | 包含 `LIKE`、`WHERE` |
| MY-P10 | 9.1 SHOW PROCEDURE STATUS | `SHOW PROCEDURE STATUS ` | 包含 `LIKE`、`WHERE` |
| MY-P11 | 5.7 PRECEDES | `CREATE TRIGGER trg AFTER DELETE ON users FOR EACH ROW PRECEDES ` | 包含 `trg_users_ai` |
| MY-P12 | 5.8 ALTER EVENT ON | `ALTER EVENT ev_cleanup ON ` | 仅/包含 `SCHEDULE` |
| MY-P13 | 5.8 ALTER EVENT ON SCHEDULE | `ALTER EVENT ev_cleanup ON SCHEDULE ` | 包含 `AT`、`EVERY` |
| MY-P14 | 5.9 随机密码 | `CREATE USER IF NOT EXISTS 'x'@'%' IDENTIFIED BY RANDOM ` | 仅/包含 `PASSWORD` |
| MY-P15 | 5.9 ALTER USER IF EXISTS | `ALTER USER IF EXISTS 'alice'@'%' ` | 包含 `IDENTIFIED BY`、`ACCOUNT LOCK`、`REQUIRE` |
| MY-P16 | 5.9 RENAME USER | `RENAME USER 'alice'@'%' ` | 仅/包含 `TO` |
| MY-P17 | 5.9 DROP USER IF EXISTS 后 | `DROP USER IF EXISTS 'alice'@'%' ` | 为空 |
| MY-P18 | 5.9 GRANT ALL PRIVILEGES | `GRANT ALL PRIVILEGES ON ` | 包含 `TABLE`、`FUNCTION`、`PROCEDURE`、`*.*` |
| MY-P19 | 5.9 反引号库.* | ``GRANT SELECT ON `app`.* `` | 仅/包含 `TO` |
| MY-P20 | 5.9 库.表 | `GRANT SELECT ON app.users ` | 仅/包含 `TO` |
| MY-P21 | 5.9 REVOKE 权限后 | `REVOKE SELECT ` | 包含 `ON`、`FROM` |
| MY-P22 | 5.9 GRANT 角色 WITH | `GRANT 'report_reader'@'%' TO 'alice'@'%' WITH ` | 包含 `ADMIN`、`GRANT` |
| MY-P23 | 5.9 SET DEFAULT ROLE ALL TO | `SET DEFAULT ROLE ALL TO ` | 包含 `'alice'@'%'`、`'root'@'localhost'` |
| MY-P24 | 5.9 SET DEFAULT ROLE NONE | `SET DEFAULT ROLE NONE ` | 仅/包含 `TO` |
| MY-P25 | 9.1 SHOW FULL TABLES | `SHOW FULL TABLES ` | 包含 `FROM`、`IN`、`LIKE`、`WHERE` |
| MY-P26 | 9.1 SHOW TABLE STATUS | `SHOW TABLE STATUS ` | 包含 `FROM`、`LIKE`、`WHERE` |
| MY-P27 | 9.1 SHOW TABLE STATUS FROM | `SHOW TABLE STATUS FROM ` | 包含 `app`、`shop` |
| MY-P28 | 9.1 SHOW SESSION | `SHOW SESSION ` | 包含 `VARIABLES`、`STATUS` |
| MY-P29 | 9.1 SHOW GLOBAL STATUS | `SHOW GLOBAL STATUS ` | 包含 `LIKE`、`WHERE` |
| MY-P30 | 9.1 SHOW ERRORS | `SHOW ERRORS ` | 包含 `LIMIT` |
| MY-P31 | 9.1 SHOW ENGINE INNODB | `SHOW ENGINE INNODB ` | 仅/包含 `STATUS` |
| MY-P32 | 9.1 SHOW KEYS FROM | `SHOW KEYS FROM ` | 包含 `users`、`orders` |
| MY-P33 | 9.1 SHOW CREATE DATABASE | `SHOW CREATE DATABASE ` | 包含 `app`、`shop` |
| MY-P34 | 9.1 SHOW FUNCTION | `SHOW FUNCTION ` | 仅/包含 `STATUS` |
| MY-P35 | 9.2 EXPLAIN TABLE | `EXPLAIN TABLE ` | 包含 `users`、`orders` |
| MY-P36 | 9.2 EXPLAIN ANALYZE TABLE | `EXPLAIN ANALYZE TABLE ` | 包含 `users`、`orders` |
| MY-P37 | 9.2 EXPLAIN UPDATE WHERE | `EXPLAIN UPDATE users SET name = 'x' WHERE ` | 包含 `id`、`email` |
| MY-P38 | 9.2 EXPLAIN DELETE WHERE | `EXPLAIN DELETE FROM users WHERE ` | 包含 `id`、`email` |
| MY-P39 | 9.3 ANALYZE LOCAL | `ANALYZE LOCAL ` | 仅/包含 `TABLE` |
| MY-P40 | 9.3 CHECK TABLE FOR | `CHECK TABLE users FOR ` | 包含 `FOR UPGRADE`、`QUICK`、`EXTENDED` |
| MY-P41 | 9.3 CHECKSUM TABLE | `CHECKSUM TABLE ` | 包含 `users`、`orders` |
| MY-P42 | 9.3 OPTIMIZE NO_WRITE_TO_BINLOG | `OPTIMIZE NO_WRITE_TO_BINLOG ` | 仅/包含 `TABLE` |
| MY-P43 | 9.3 REPAIR 选项 | `REPAIR TABLE users QUICK ` | 包含 `QUICK`、`EXTENDED`、`USE_FRM` |
| MY-P44 | 9.3 FLUSH 逗号续项 | `FLUSH PRIVILEGES, ` | 包含 `TABLES`、`LOGS`、`STATUS` |
| MY-P45 | 9.3 KILL QUERY 后 | `KILL QUERY ` | 为空 |
| MY-P46 | 9.3 RESET PERSIST | `RESET PERSIST ` | 包含 `autocommit`、`sql_mode` |
| MY-P47 | 9.3 PURGE MASTER | `PURGE MASTER ` | 仅/包含 `LOGS` |
| MY-P48 | 管理 CHANGE REPLICATION SOURCE | `CHANGE REPLICATION SOURCE TO ` | 包含 `SOURCE_HOST`、`SOURCE_PORT`、`SOURCE_USER` |
| MY-P49 | 管理 START REPLICA | `START REPLICA ` | 包含 `IO_THREAD`、`SQL_THREAD` |
| MY-P50 | 管理 INSTALL | `INSTALL ` | 仅/包含 `PLUGIN` |
| MY-P51 | 管理 UNINSTALL | `UNINSTALL ` | 仅/包含 `PLUGIN` |

### 1.5 事务、SET 与存储程序语句（对应第 7、8、11 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MY-T01 | 7 START TRANSACTION WITH CONSISTENT | `START TRANSACTION WITH CONSISTENT ` | 仅/包含 `SNAPSHOT` |
| MY-T02 | 7 START TRANSACTION 逗号续项 | `START TRANSACTION READ ONLY, ` | 包含 `READ WRITE`、`READ ONLY`、`WITH CONSISTENT SNAPSHOT` |
| MY-T03 | 7 COMMIT AND CHAIN | `COMMIT AND CHAIN ` | 包含 `NO`、`RELEASE` |
| MY-T04 | 7 LOCK TABLES READ LOCAL, | `LOCK TABLES users READ LOCAL, ` | 包含 `users`、`orders` |
| MY-T05 | 7 LOCK TABLES alias | `LOCK TABLES users WRITE, orders AS o ` | 包含 `READ`、`WRITE` |
| MY-T06 | 7 XA END SUSPEND | `XA END xid SUSPEND ` | 仅/包含 `FOR` |
| MY-T07 | 7 XA END SUSPEND FOR | `XA END xid SUSPEND FOR ` | 仅/包含 `MIGRATE` |
| MY-T08 | 7 XA COMMIT ONE PHASE | `XA COMMIT xid ONE ` | 仅/包含 `PHASE` |
| MY-T09 | 7 XA RECOVER CONVERT XID | `XA RECOVER CONVERT ` | 仅/包含 `XID` |
| MY-S01 | 8 SET PERSIST_ONLY | `SET PERSIST_ONLY ` | 包含 `autocommit`、`sql_mode`、`time_zone` |
| MY-S02 | 8 SET GLOBAL TRANSACTION | `SET GLOBAL TRANSACTION ` | 包含 `ISOLATION`、`READ` |
| MY-S03 | 8 SET NAMES COLLATE | `SET NAMES utf8mb4 COLLATE ` | 包含 `utf8mb4_bin`、`utf8mb4_general_ci` |
| MY-S04 | 8 安全更新变量 | `SET sql_safe_updates = ` | 包含 `ON`、`OFF`、`0`、`1`、`DEFAULT` |
| MY-S05 | 8 @@global 变量 | `SET @@global.` | 包含 `autocommit`、`sql_mode` |
| MY-S06 | 11 HANDLER 数字错误码后 | `DECLARE CONTINUE HANDLER FOR 1062 ` | 包含 `SELECT`、`SET`、`BEGIN` |
| MY-S07 | 11 IF/ELSEIF/ELSE ... END | `CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; ELSEIF x THEN SELECT 2; ELSE SELECT 3; END ` | 包含 `IF`、`CASE`、`LOOP`、`WHILE` |
| MY-S08 | 11 CASE ... END | `CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT 1; END ` | 包含 `IF`、`CASE`、`LOOP`、`WHILE` |
| MY-S09 | 11 LEAVE/ITERATE 标签后 | `CREATE PROCEDURE p() BEGIN lbl: LOOP LEAVE ` | 为空 |
| MY-S10 | 11 RESIGNAL SET 表达式 | `RESIGNAL SET MESSAGE_TEXT = ` | 包含 `NOW`、`CONCAT` |
| MY-S11 | 11 GET DIAGNOSTICS 逗号续项 | `GET CURRENT DIAGNOSTICS @a = NUMBER, @b ` | 仅/包含 `=` |
| MY-S12 | 11 OPEN | `OPEN ` | 为空 |
| MY-S13 | 11 CLOSE | `CLOSE cur ` | 为空 |

---

## 2. MSSQL 测试用例

### 2.1 查询、表源与子查询（对应 MSSQL_SYNTAX.md 第 3 节）

| ID | 语法位置 | 输入 SQL（光标末尾） | 期望 |
| --- | --- | --- | --- |
| MS-Q01 | 1.2 多语句分号 | `SELECT 1; SELECT * FROM dbo.users WHERE ` | 包含 `id`、`name`、`email` |
| MS-Q02 | 1.2 USE 后多语句 | `USE app; SELECT * FROM users WHERE ` | 包含 `id`、`name`、`email` |
| MS-Q03 | 3.1 DISTINCT TOP | `SELECT DISTINCT TOP (10) ` | 包含 `ABS`、`AVG`、`COUNT` |
| MS-Q04 | 3.1 SELECT INTO | `SELECT * INTO #tmp FROM ` | 包含 `dbo.users`、`dbo.orders` |
| MS-Q05 | 3.1 OFFSET/FETCH 后 OPTION | `SELECT * FROM dbo.users ORDER BY id OFFSET 0 ROWS FETCH FIRST 10 ROWS ONLY ` | 仅/包含 `OPTION` |
| MS-Q06 | 3.1 OFFSET 后 | `SELECT * FROM dbo.users ORDER BY id OFFSET ` | 为空 |
| MS-Q07 | 3.5 FOR XML AUTO, | `SELECT * FROM dbo.users FOR XML AUTO, ` | 包含 `ROOT`、`ELEMENTS`、`XSINIL`、`TYPE` |
| MS-Q08 | 3.5 FOR XML PATH (...) 后 | `SELECT * FROM dbo.users FOR XML PATH ('row') ` | 包含 `ROOT`、`ELEMENTS`、`XSINIL`、`TYPE` |
| MS-Q09 | 3.5 FOR JSON AUTO, | `SELECT * FROM dbo.users FOR JSON AUTO, ` | 包含 `ROOT`、`INCLUDE_NULL_VALUES`、`WITHOUT_ARRAY_WRAPPER` |
| MS-Q10 | 3.4 GROUPING SETS 续列 | `SELECT * FROM dbo.users GROUP BY GROUPING SETS (id, ` | 包含 `email`、`name` |
| MS-Q11 | 3.4 HAVING | `SELECT * FROM dbo.users HAVING ` | 包含 `email`、`id`、`COUNT` |
| MS-Q12 | 3.3 JOIN ON 列 | `SELECT * FROM dbo.users AS u JOIN dbo.orders AS o ON ` | 包含 `id`、`email`、`amount`、`user_id` |
| MS-Q13 | 3.3 CROSS APPLY | `SELECT * FROM dbo.users CROSS APPLY ` | 包含 `dbo.orders`、`dbo.v_users` |
| MS-Q14 | 3.3 OUTER APPLY | `SELECT * FROM dbo.users OUTER APPLY ` | 包含 `dbo.orders`、`dbo.v_users` |
| MS-Q15 | 3.3 VALUES 派生表 | `SELECT * FROM (VALUES (1, 'a')) AS t (id, name) WHERE t.` | 仅/包含 `id`、`name` |
| MS-Q16 | 3.3 带表提示 JOIN ON | `SELECT * FROM dbo.users u JOIN dbo.orders o WITH (NOLOCK) ON ` | 包含 `id`、`email`、`amount`、`user_id` |
| MS-Q17 | 3.3 FULL OUTER JOIN ON | `SELECT * FROM dbo.users FULL OUTER JOIN orders ON ` | 包含 `id`、`email`、`amount` |
| MS-Q18 | 3.3 LEFT JOIN 后 WHERE | `SELECT * FROM dbo.users LEFT OUTER JOIN orders o ON u.id = o.user_id WHERE ` | 包含 `email`、`id`、`amount` |
| MS-Q19 | 3.3 JOIN 后表名 | `SELECT * FROM dbo.users INNER JOIN ` | 包含 `dbo.orders`、`dbo.users` |
| MS-Q20 | 3.1 标量子查询 | `SELECT * FROM dbo.users WHERE id = (SELECT ` | 包含 `email`、`id` |
| MS-Q21 | 3.1 IN 子查询 | `SELECT * FROM dbo.users WHERE id IN (SELECT ` | 包含 `email`、`id` |
| MS-Q22 | 3.1 EXISTS 相关子查询 WHERE | `SELECT * FROM dbo.users WHERE id = 1 AND EXISTS (SELECT 1 FROM dbo.orders WHERE ` | 包含 `amount`、`user_id` |
| MS-Q23 | 3.3 别名限定列 | `SELECT u.* FROM dbo.users u WHERE u.` | 仅/包含 `email`、`id`、`name` |
| MS-Q24 | 3.3 派生表别名列 | `SELECT * FROM (SELECT id FROM dbo.users) x WHERE x.` | 仅/包含 `id` |
| MS-Q25 | 3.2 CTE 别名列 | `WITH cte AS (SELECT id, name FROM dbo.users) SELECT * FROM cte WHERE cte.` | 仅/包含 `id`、`name` |
| MS-Q26 | 3.2 CTE 表别名列 | `WITH cte AS (SELECT id FROM dbo.users) SELECT * FROM cte c WHERE c.` | 仅/包含 `id` |
| MS-Q27 | 3.3 临时表 WHERE | `SELECT * FROM #tmp WHERE ` | 不为空（至少包含 `ABS`，不返回错误表列） |
| MS-Q28 | 3.3 表变量 WHERE | `SELECT * FROM @t WHERE ` | 不为空（至少包含 `ABS`） |
| MS-Q29 | 3.1 UNION 后 WHERE | `SELECT * FROM dbo.users UNION SELECT * FROM dbo.orders WHERE ` | 包含 `amount`、`user_id` |

### 2.2 DML（对应第 4 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MS-D01 | 4.1 多行 VALUES 续行 | `INSERT INTO dbo.users (id, name) VALUES (1, 'a'), (` | 包含 `DEFAULT`、`NULL` |
| MS-D02 | 4.1 INSERT SELECT FROM | `INSERT INTO dbo.users (id) SELECT id FROM ` | 包含 `dbo.orders`、`dbo.v_users` |
| MS-D03 | 4.2 UPDATE TOP SET | `UPDATE TOP (10) dbo.users SET ` | 包含 `email`、`id`、`name` |
| MS-D04 | 4.2 UPDATE FROM JOIN | `UPDATE u SET u.name = 'x' FROM dbo.users u JOIN ` | 包含 `dbo.orders`、`dbo.users` |
| MS-D05 | 4.2 UPDATE 复合赋值 | `UPDATE dbo.users SET name += 'x' ` | 包含 `WHERE`、`FROM` |
| MS-D06 | 4.2 UPDATE 后 WHERE | `UPDATE dbo.users SET name = 'x' WHERE ` | 包含 `email`、`id`、`name` |
| MS-D07 | 4.2 UPDATE OUTPUT INSERTED 列 | `UPDATE dbo.users SET name = 'x' OUTPUT INSERTED.` | 仅/包含 `email`、`id`、`name` |
| MS-D08 | 4.3 DELETE TOP WHERE | `DELETE TOP (10) FROM dbo.users WHERE ` | 包含 `email`、`id`、`name` |
| MS-D09 | 4.3 DELETE alias FROM JOIN ON | `DELETE u FROM dbo.users u JOIN dbo.orders o ON ` | 包含 `email`、`id`、`amount`、`user_id` |
| MS-D10 | 4.4 MERGE NOT MATCHED BY SOURCE THEN | `MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED BY SOURCE THEN ` | 仅/包含 `UPDATE`、`DELETE` |
| MS-D11 | 4.4 MERGE INSERT 列后 | `MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT (name) ` | 包含 `VALUES`、`DEFAULT`、`OUTPUT` |
| MS-D12 | 4.4 MERGE NOT MATCHED BY SOURCE AND | `MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED BY SOURCE AND ` | 包含 `email`、`id`、`name` |
| MS-D13 | 4.5 TRUNCATE PARTITIONS | `TRUNCATE TABLE dbo.users WITH (PARTITIONS (` | 为空 |

### 2.3 DDL（对应第 5 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MS-C01 | 5.1 filespec 选项 | `CREATE DATABASE db ON (` | 包含 `NAME`、`FILENAME`、`SIZE`、`MAXSIZE`、`FILEGROWTH` |
| MS-C02 | 5.1 PRIMARY filespec 续项 | `CREATE DATABASE db ON PRIMARY (NAME = 'x', ` | 包含 `FILENAME`、`SIZE`、`MAXSIZE`、`FILEGROWTH` |
| MS-C03 | 5.1 ALTER DATABASE ADD FILE | `ALTER DATABASE app ADD FILE (` | 包含 `NAME`、`FILENAME`、`SIZE` |
| MS-C04 | 5.1 MODIFY NAME 后 | `ALTER DATABASE app MODIFY NAME = ` | 为空 |
| MS-C05 | 5.1 DROP DATABASE IF EXISTS | `DROP DATABASE IF EXISTS ` | 包含 `app` |
| MS-C06 | 5.2 临时表定义 | `CREATE TABLE #tmp (` | 包含 `CONSTRAINT`、`PRIMARY`、`UNIQUE`、`FOREIGN`、`CHECK` |
| MS-C07 | 5.2 表变量 TABLE ( | `DECLARE @t TABLE (` | 包含 `PRIMARY`、`UNIQUE`、`CHECK`、`DEFAULT` |
| MS-C08 | 5.2 表变量 AS TABLE ( | `DECLARE @t AS TABLE (` | 包含 `PRIMARY`、`UNIQUE`、`CHECK` |
| MS-C09 | 5.2 计算列 PERSISTED 后 | `CREATE TABLE dbo.t (id INT, c AS id + 1 PERSISTED ` | 包含 `NOT`、`PRIMARY`、`CHECK` |
| MS-C10 | 5.2 主键约束 WITH 索引选项 | `CREATE TABLE dbo.t (id INT CONSTRAINT pk PRIMARY KEY CLUSTERED (id) WITH (` | 包含 `ONLINE`、`MAXDOP`、`DATA_COMPRESSION`、`FILLFACTOR` |
| MS-C11 | 5.2 TEXTIMAGE_ON | `CREATE TABLE dbo.t (id INT) TEXTIMAGE_ON ` | 包含 `DEFAULT`、`PRIMARY` |
| MS-C12 | 5.2 时态表 SYSTEM_VERSIONING = | `CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ` | 仅/包含 `ON`、`OFF` |
| MS-C13 | 5.2 表选项逗号续项 | `CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON, ` | 包含 `DATA_COMPRESSION`、`LOCK_ESCALATION`、`XML_COMPRESSION` |
| MS-C14 | 5.2 XML_COMPRESSION | `CREATE TABLE dbo.t (id INT) WITH (XML_COMPRESSION = ` | 仅/包含 `ON`、`OFF` |
| MS-C15 | 5.2 DATA_COMPRESSION ON | `CREATE TABLE dbo.t (id INT) WITH (DATA_COMPRESSION = PAGE ON ` | 仅/包含 `PARTITIONS` |
| MS-C16 | 5.2 PERIOD FOR SYSTEM_TIME 列 | `CREATE TABLE dbo.t (id INT, PERIOD FOR SYSTEM_TIME (id, ` | 包含 `id` |
| MS-C17 | 5.3 WITH NOCHECK ADD | `ALTER TABLE dbo.users WITH NOCHECK ADD ` | 包含 `COLUMN`、`CONSTRAINT`、`PRIMARY`、`FOREIGN` |
| MS-C18 | 5.3 NOCHECK CONSTRAINT | `ALTER TABLE dbo.users NOCHECK CONSTRAINT ` | 包含 `ALL`、`PK_users`、`FK_users_orders` |
| MS-C19 | 5.3 DROP CONSTRAINT IF | `ALTER TABLE dbo.users DROP CONSTRAINT IF ` | 仅/包含 `EXISTS` |
| MS-C20 | 5.3 SET SYSTEM_VERSIONING ON 选项 | `ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (` | 包含 `HISTORY_TABLE`、`DATA_CONSISTENCY_CHECK`、`HISTORY_RETENTION_PERIOD` |
| MS-C21 | 5.3 HISTORY_TABLE | `ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (HISTORY_TABLE = ` | 包含 `dbo.users`、`dbo.orders` |
| MS-C22 | 5.3 SET DATA_COMPRESSION | `ALTER TABLE dbo.users SET (DATA_COMPRESSION = ` | 仅/包含 `NONE`、`ROW`、`PAGE` |
| MS-C23 | 5.3 ALTER COLUMN COLLATE | `ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) COLLATE ` | 包含 `Chinese_PRC_CI_AS`、`DATABASE_DEFAULT` |
| MS-C24 | 5.4 UNIQUE CLUSTERED 后 | `CREATE UNIQUE CLUSTERED INDEX ix ON dbo.users (id) ` | 包含 `INCLUDE`、`WHERE`、`WITH`、`ON` |
| MS-C25 | 5.4 多列索引续列 | `CREATE INDEX ix ON dbo.users (id DESC, name ASC, ` | 包含 `email`、`id`、`name` |
| MS-C26 | 5.4 INCLUDE 续列 | `CREATE INDEX ix ON dbo.users (id) INCLUDE (name, ` | 包含 `email`、`id` |
| MS-C27 | 5.4 筛选索引 WHERE | `CREATE INDEX ix ON dbo.users (id) WHERE id > 0 AND ` | 包含 `email`、`id`、`name` |
| MS-C28 | 5.4 索引选项逗号续项 | `CREATE INDEX ix ON dbo.users (id) WITH (FILLFACTOR = 80, ` | 包含 `ONLINE`、`MAXDOP`、`DATA_COMPRESSION` |
| MS-C29 | 5.4 WITH 后 ON 存储 | `CREATE INDEX ix ON dbo.users (id) WITH (MAXDOP = 4) ON ` | 包含 `DEFAULT`、`PRIMARY` |
| MS-C30 | 5.4 非聚集列存储列 | `CREATE NONCLUSTERED COLUMNSTORE INDEX ncci ON dbo.users (` | 包含 `email`、`id`、`name` |
| MS-C31 | 5.4 聚集列存储 ORDER 列 | `CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ORDER (` | 包含 `email`、`id`、`name` |
| MS-C32 | 5.4 聚集列存储 ORDER 后 | `CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ORDER (id ASC) ` | 包含 `WITH`、`ON` |
| MS-C33 | 5.4.5 ALTER INDEX ALL REBUILD WITH | `ALTER INDEX ALL ON dbo.users REBUILD WITH (` | 包含 `ONLINE`、`MAXDOP`、`DATA_COMPRESSION` |
| MS-C34 | 5.4.5 ALTER INDEX REORGANIZE | `ALTER INDEX ix ON dbo.users REORGANIZE ` | 包含 `PARTITION`、`WITH` |
| MS-C35 | 5.4.5 ALTER INDEX SET 开关值 | `ALTER INDEX ix ON dbo.users SET (ALLOW_ROW_LOCKS = ` | 仅/包含 `ON`、`OFF` |
| MS-C36 | 5.4.5 DROP INDEX IF EXISTS ON | `DROP INDEX IF EXISTS ix ON ` | 包含 `dbo.users`、`dbo.orders` |
| MS-C37 | 5.5 CREATE OR ALTER VIEW | `CREATE OR ALTER VIEW dbo.v AS SELECT * FROM ` | 包含 `dbo.users`、`dbo.orders` |
| MS-C38 | 5.5 VIEW SCHEMABINDING 逗号续项 | `CREATE VIEW dbo.v WITH SCHEMABINDING, ` | 包含 `ENCRYPTION`、`VIEW_METADATA` |
| MS-C39 | 5.5 WITH CHECK OPTION | `CREATE VIEW dbo.v AS SELECT * FROM dbo.users WHERE id = 1 WITH ` | 仅/包含 `CHECK` |

### 2.4 例程、触发器、其它 DDL、安全与管理（对应第 5.6–5.10、6–9 节）

| ID | 语法位置 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| MS-R01 | 5.6 存储过程体内 WHERE | `CREATE PROCEDURE dbo.p AS BEGIN SELECT * FROM dbo.users WHERE ` | 包含 `email`、`id`、`name` |
| MS-R02 | 5.6 存储过程体内 UPDATE SET | `CREATE PROCEDURE dbo.p AS BEGIN UPDATE dbo.users SET ` | 包含 `email`、`id`、`name` |
| MS-R03 | 5.6 ALTER PROCEDURE AS | `ALTER PROCEDURE dbo.p AS ` | 包含 `SELECT`、`UPDATE`、`BEGIN` |
| MS-R04 | 5.6 函数参数默认值后 RETURNS | `CREATE FUNCTION dbo.f (@a INT = 0) RETURNS ` | 包含 `INT`、`NVARCHAR`、`TABLE` |
| MS-R05 | 5.6 多语句 TVF 返回表 | `CREATE FUNCTION dbo.f () RETURNS @t TABLE (` | 包含 `PRIMARY`、`UNIQUE`、`CHECK` |
| MS-R06 | 5.7 触发器多事件续项 | `CREATE TRIGGER tr ON dbo.users AFTER INSERT, UPDATE ` | 包含 `AS`、`NOT` |
| MS-R07 | 5.7 NOT FOR REPLICATION | `CREATE TRIGGER tr ON dbo.users AFTER INSERT NOT FOR ` | 仅/包含 `REPLICATION` |
| MS-R08 | 5.7 服务器级 DDL 触发器 | `CREATE TRIGGER tr ON ALL SERVER FOR ` | 包含 `LOGON`、`CREATE_TABLE`、`ALTER_TABLE` |
| MS-R09 | 5.8 CREATE LOGIN WITH | `CREATE LOGIN l WITH ` | 包含 `PASSWORD`、`DEFAULT_DATABASE`、`CHECK_POLICY` |
| MS-R10 | 5.8 CREATE SYNONYM FOR dbo. | `CREATE SYNONYM dbo.syn FOR dbo.` | 仅/包含 `users`、`orders`、`v_users` |
| MS-R11 | 5.8 CREATE TYPE AS TABLE 续项 | `CREATE TYPE dbo.udt AS TABLE (id INT, ` | 包含 `PRIMARY`、`UNIQUE`、`CHECK` |
| MS-R12 | 5.8 PARTITION SCHEME TO | `CREATE PARTITION SCHEME ps AS PARTITION pf TO (PRIMARY, ` | 包含 `DEFAULT`、`PRIMARY` |
| MS-R13 | 5.9 GRANT 多权限 | `GRANT SELECT, INSERT ` | 包含 `ON`、`TO` |
| MS-R14 | 5.9 REVOKE GRANT OPTION FOR | `REVOKE GRANT OPTION FOR ` | 包含 `ON`、`FROM` |
| MS-R15 | 5.9 REVOKE FROM 主体 | `REVOKE SELECT ON OBJECT::dbo.users FROM ` | 包含 `PUBLIC`、`dbo` |
| MS-R16 | 5.9 DENY ON DATABASE | `DENY SELECT ON DATABASE::app TO ` | 包含 `PUBLIC`、`dbo` |
| MS-R17 | 5.9 GRANT EXECUTE ON OBJECT | `GRANT EXECUTE ON OBJECT::dbo.sp_test TO ` | 包含 `PUBLIC`、`dbo` |
| MS-S01 | 7 SET ANSI_NULLS | `SET ANSI_NULLS ` | 仅/包含 `ON`、`OFF` |
| MS-S02 | 7 SET ANSI_PADDING | `SET ANSI_PADDING ` | 仅/包含 `ON`、`OFF` |
| MS-S03 | 7 SET ANSI_WARNINGS | `SET ANSI_WARNINGS ` | 仅/包含 `ON`、`OFF` |
| MS-S04 | 7 SET ARITHABORT | `SET ARITHABORT ` | 仅/包含 `ON`、`OFF` |
| MS-S05 | 7 SET CONCAT_NULL_YIELDS_NULL | `SET CONCAT_NULL_YIELDS_NULL ` | 仅/包含 `ON`、`OFF` |
| MS-S06 | 7 SET NUMERIC_ROUNDABORT | `SET NUMERIC_ROUNDABORT ` | 仅/包含 `ON`、`OFF` |
| MS-S07 | 7 SET FMTONLY | `SET FMTONLY ` | 仅/包含 `ON`、`OFF` |
| MS-S08 | 7 SET SHOWPLAN_ALL | `SET SHOWPLAN_ALL ` | 仅/包含 `ON`、`OFF` |
| MS-S09 | 7 SET IMPLICIT_TRANSACTIONS | `SET IMPLICIT_TRANSACTIONS ` | 仅/包含 `ON`、`OFF` |
| MS-S10 | 7 SET STATISTICS XML | `SET STATISTICS XML ` | 仅/包含 `ON`、`OFF` |
| MS-S11 | 7 SET LOCK_TIMEOUT | `SET LOCK_TIMEOUT ` | 为空 |
| MS-S12 | 7 SET ROWCOUNT | `SET ROWCOUNT ` | 为空 |
| MS-S13 | 7 SET CONTEXT_INFO | `SET CONTEXT_INFO ` | 为空 |
| MS-S14 | 5.10 BEGIN TRAN WITH | `BEGIN TRAN t ` | 仅/包含 `WITH` |
| MS-S15 | 5.10 BEGIN TRAN WITH MARK 后 | `BEGIN TRAN t WITH MARK ` | 为空 |
| MS-S16 | 5.10 SET TRANSACTION 后 | `SET TRANSACTION ISOLATION LEVEL SNAPSHOT ` | 为空 |
| MS-S17 | 8 游标 DECLARE 查询 WHERE | `DECLARE cur CURSOR FOR SELECT * FROM dbo.users WHERE ` | 包含 `email`、`id`、`name` |
| MS-S18 | 8 SET 游标查询 WHERE | `SET @cur = CURSOR FOR SELECT * FROM dbo.users WHERE ` | 包含 `email`、`id`、`name` |
| MS-S19 | 8 OPEN / CLOSE / DEALLOCATE | `OPEN ` / `CLOSE ` / `DEALLOCATE ` | 为空 |
| MS-A01 | 6.1 表提示 LIST 后逗号续项 | `SELECT * FROM dbo.users WITH (INDEX(0), ` | 包含 `NOLOCK`、`HOLDLOCK`、`UPDLOCK` |
| MS-A02 | 6.2 查询提示 MAXRECURSION 后 | `SELECT * FROM dbo.users OPTION (MAXRECURSION 0, ` | 包含 `RECOMPILE`、`MAXDOP`、`USE HINT` |
| MS-A03 | 6.2 查询提示 FAST 后 | `SELECT * FROM dbo.users OPTION (FAST 10, ` | 包含 `RECOMPILE`、`MAXDOP` |
| MS-A04 | 6.2 查询提示 USE HINT 后 | `SELECT * FROM dbo.users OPTION (USE HINT ('x'), ` | 包含 `RECOMPILE`、`FORCE ORDER` |
| MS-A05 | 6.2 查询提示 FORCE ORDER 后 | `SELECT * FROM dbo.users OPTION (FORCE ORDER, ` | 包含 `RECOMPILE`、`MAXDOP` |
| MS-A06 | 6.2 查询提示 PARAMETERIZATION 后 | `SELECT * FROM dbo.users OPTION (PARAMETERIZATION SIMPLE, ` | 包含 `RECOMPILE`、`MAXDOP` |
| MS-A07 | 6.3 MERGE 目标带 HOLDLOCK | `MERGE INTO dbo.users WITH (HOLDLOCK) USING ` | 包含 `dbo.orders`、`dbo.users` |
| MS-A08 | 6.6 DBCC FREEPROCCACHE | `DBCC FREEPROCCACHE ` | 仅/包含 `WITH` |
| MS-A09 | 6.6 DBCC CHECKIDENT ( | `DBCC CHECKIDENT (` | 为空 |
| MS-A10 | 9 BACKUP LOG WITH ( | `BACKUP LOG app TO DISK = 'x' WITH (` | 包含 `INIT`、`COPY_ONLY`、`COMPRESSION`、`NORECOVERY` |
| MS-A11 | 9 RESTORE LOG WITH ( | `RESTORE LOG app FROM DISK = 'x' WITH (` | 包含 `NORECOVERY`、`RECOVERY`、`STOPAT` |
| MS-A12 | 9 SHUTDOWN WITH NOWAIT 后 | `SHUTDOWN WITH NOWAIT ` | 为空 |
| MS-A13 | 8 EXECUTE | `EXECUTE ` | 包含 `dbo.sp_test` |
| MS-A14 | 8 存储过程调用参数区 | `EXEC dbo.sp_test @id ` | 为空 |
| MS-A15 | 6.1 DELETE WITH 表提示后 WHERE | `DELETE FROM dbo.users WITH (ROWLOCK) WHERE ` | 已知缺口（见 3.2） |
| MS-A16 | 6.1 UPDATE WITH 表提示后 SET | `UPDATE dbo.users WITH (UPDLOCK) SET ` | 已知缺口（见 3.2） |

---

## 3. 按语法文档应当支持、但当前尚未满足的用例（`#[ignore]`）

以下用例仍写入测试文件，但标记 `#[ignore = "..."]`，用于记录缺口；实现修复后移除 `#[ignore]` 即可作为回归测试。

### 3.1 MySQL 已知缺口

| ID | 输入 SQL | 文档依据与期望 | 当前表现 |
| --- | --- | --- | --- |
| MY-G01 | `SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ` | 3.3 一个表可跟多个索引提示，逗号后应补全 `USE`、`IGNORE`、`FORCE` | 落到表源状态，返回表名 |
| MY-G02 | `INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE name = new.` | 4.1 8.0.20+ 行别名 `new` 应解析为列限定，补全 `id`、`name`、`email` | 返回空 |
| MY-G03 | `CREATE DEFINER = CURRENT_USER PROCEDURE p () ` | 5.6 例程定义头之后应补全 `COMMENT`、`LANGUAGE`、`DETERMINISTIC`、`BEGIN`、`SELECT` | 落入通用 `create` 关键字列表，无例程特征/语句体 |
| MY-G04 | `CREATE PROCEDURE p() BEGIN IF v THEN SELECT * FROM users WHERE ` | 11 存储程序 `IF` 块内语句上下文仍是 SELECT 的 WHERE 子句 | 子句分类为 `select`（列候选仍出现） |
| MY-G05 | `CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT * FROM users WHERE ` | 11 `CASE` 分支内语句体中的 WHERE 应补全列 | 子句分类为 `mysql-case-tail`，仅给 `ELSE/END/WHEN` |
| MY-G06 | `UPDATE LOW_PRIORITY IGNORE users SET ` | 4.3 带修饰符的 UPDATE 后 `SET` 应补全列名 | 只返回 `IGNORE` 与函数，无列名 |
| MY-G07 | `SELECT COUNT(DISTINCT ` | 10.2 聚合函数参数表达式应补全列名/表达式 | 返回空（无列名） |
| MY-G08 | `SET @x = 1; SELECT * FROM users WHERE ` | 1.2 分号分隔多语句，第二条语句 WHERE 应为列上下文 | 子句分类为 `select`（列候选仍出现） |
| MY-G09 | ``SELECT * FROM `app`.`users` WHERE `` | 1.1 反引号库限定名后 WHERE 应为列上下文 | 子句分类为 `select`（列候选仍出现） |
| MY-G10 | `CREATE PROCEDURE p() BEGIN WHILE x DO END ` | 11 `END` 关闭 `WHILE` 后应接 `WHILE` 或语句体 | 仍提示 `DO` |

### 3.2 MSSQL 已知缺口

| ID | 输入 SQL | 文档依据与期望 | 当前表现 |
| --- | --- | --- | --- |
| MS-G01 | `SELECT * FROM dbo.users FOR XML PATH ('row'), ROOT ('root'), ELEMENTS XSINIL ` | 3.5 `FOR XML` 子句结束后不应再回到 FROM 表源 | 落入 `from`，返回表名 |
| MS-G02 | `SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER ` | 3.5 `FOR JSON` 子句结束后不应再回到 FROM 表源 | 落入 `from`，返回表名 |
| MS-G03 | `SELECT * FROM dbo.users GROUP BY id WITH ROLLUP ` | 3.4 `WITH ROLLUP` 后应可接 `HAVING`/`ORDER BY`/`OPTION` | 返回空 |
| MS-G04 | `SELECT TOP (10) WITH TIES ` | 3.1 `TOP ... WITH TIES` 后应进入 SELECT 列表（列/表达式） | 子句为 `with`，只返回通用关键字，无列名 |
| MS-G05 | `SELECT CASE WHEN ` | 3.1 `CASE` 条件表达式应补全列名 | 子句为 `select`，无列名 |
| MS-G06 | `INSERT TOP (10) INTO dbo.users (` | 4.1 `INSERT TOP (n) INTO tbl (col...)` 应补全列名 | 子句为 `into`，返回表名 |
| MS-G07 | `INSERT INTO dbo.users (id) OUTPUT INSERTED.id, DELETED.id ` | 4.1 `OUTPUT` 列表结束后应可接 `VALUES`/`INTO`/`SELECT` 等 | 落入 `into`，返回表名 |
| MS-G08 | `UPDATE dbo.users WITH (UPDLOCK) SET ` | 4.2 目标表带表提示后 `SET` 应补全列名 | 返回空 |
| MS-G09 | `DELETE FROM dbo.users WITH (ROWLOCK) WHERE ` | 4.3 目标表带表提示后 `WHERE` 应补全列名 | 返回空 |
| MS-G10 | `MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN DELETE ` | 4.4 `DELETE` 分支结束后应可接下一个 `WHEN`/`OUTPUT`/`OPTION` | 落入 `on`，返回列与函数 |
| MS-G11 | `MERGE INTO users t USING orders s ON t.id = s.id OUTPUT $action, ` | 4.4 `OUTPUT` 列表应补全 `INSERTED.*`、`DELETED.*` | 落入 `on`，返回列与函数 |
| MS-G12 | `ALTER TABLE dbo.users ADD PERIOD FOR ` | 5.3 `ADD PERIOD FOR SYSTEM_TIME` | 返回空 |
| MS-G13 | `ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) MASKED WITH (` | 5.3 列 `MASKED WITH (FUNCTION = ...)` 应提示 `FUNCTION` | 落入表选项 `table-option`，返回 `DATA_COMPRESSION` 等 |
| MS-G14 | `DECLARE @a INT = 1, @b ` | 8 多变量 DECLARE 后续变量应补全数据类型 | 返回通用关键字，不含 `INT`/`NVARCHAR` |
| MS-G15 | `CREATE ASSEMBLY a FROM 'x' WITH (` | 5.10 `CREATE ASSEMBLY` 的 `WITH` 选项不应套用表提示 | 落入 `table-hint`，返回 `NOLOCK` 等 |
| MS-G16 | `CREATE PARTITION FUNCTION pf (INT) AS RANGE RIGHT FOR VALUES (1, ` | 5.8 分区函数 `VALUES (1, ...)` 不应回到语句起始关键字 | 子句为 `statement-start`，返回 `SELECT` 等 |
| MS-G17 | `BEGIN CATCH SELECT * FROM dbo.users WHERE ` | 8 `BEGIN CATCH` 后语句内 WHERE 应补全列名 | 子句为 `mssql-statement-start`，仅返回语句起始关键字、无列名 |
| MS-G18 | `DROP PROCEDURE IF `（以及 `DROP TYPE/SYNONYM/SEQUENCE/USER/ROLE/LOGIN IF `） | 5.8 DDL 的 `IF EXISTS` 应在 `IF` 后补全 `EXISTS` | 分别返回过程名/空列表，不含 `EXISTS`；`DROP SCHEMA IF ` 返回架构名 |

---

## 4. 后续补全验证建议

修复上述缺口后，可按以下顺序扩展：
1. 将第 3 节用例去掉 `#[ignore]`，全部转为通过；
2. 将 `FOR XML/JSON` 尾随选项组合（`ROOT`、`ELEMENTS`、`TYPE`、`BINARY BASE64`、`INCLUDE_NULL_VALUES` 等）按任意顺序组合参数化；
3. 为 MSSQL 表提示组合（`INDEX`、`FORCESEEK`、`SPATIAL_WINDOW_MAX_CELLS`）与查询提示组合增加交叉用例；
4. 为 MySQL 的存储程序嵌套块（`IF`/`CASE`/`LOOP`/`WHILE`/`REPEAT`）和 `DEFINER`/`ALGORITHM`/`SQL SECURITY` 头部组合增加用例。

---

## 5. 与语法文档逐节对比的漏项审计

以下为对照 `MySQL_SYNTAX.md` / `MSSQL_SYNTAX.md` 逐节检查后，仍存在的覆盖漏项与行为差异。

### 5.1 MariaDB 方言（MySQL_SYNTAX.md 第 12 节）

现有测试几乎没有以 `Dialect::MariaDb` 运行，第 12 节差异表基本没有用例。对应断言：
- 缺口：`mariadb_syntax_audit_gaps`（`#[ignore]`）
- 已支持回归：`mariadb_supported_syntax_follows_doc`

| 差异项 | 文档语法 | 当前表现 |
| --- | --- | --- |
| `CREATE OR REPLACE` | MariaDB 支持 TABLE / PROCEDURE / FUNCTION / TRIGGER / VIEW | `CREATE OR REPLACE ` 只返回 `VIEW`；直接输入 `CREATE OR REPLACE TABLE/PROCEDURE/FUNCTION/TRIGGER ...` 能进入对应状态（已纳入回归） |
| `RETURNING` | MariaDB 10.5+：INSERT / REPLACE / DELETE ... RETURNING | `INSERT ... VALUES (...) ` 有 `RETURNING`；`REPLACE ... VALUES (...) `、`REPLACE ... SET ... `、`DELETE ... WHERE ... ` 无 `RETURNING` |
| `CREATE SEQUENCE` | `CREATE [OR REPLACE] SEQUENCE ...` 及 `AS/INCREMENT BY/START WITH/NO .../CYCLE/CACHE` | `CREATE SEQUENCE seq1 ` 无任何序列选项建议；`CREATE OR REPLACE SEQUENCE seq1 `、`CREATE SEQUENCE seq1 AS/NO/START WITH 1/INCREMENT BY 1 ...` 后均为空 |
| `NEXT VALUE FOR` / `PREVIOUS VALUE FOR` | MariaDB 序列函数 | 落入普通 SELECT 表达式，无序列名补全（退化为函数候选） |
| 存储过程参数默认值 | `IN p INT DEFAULT 0` | `CREATE PROCEDURE p(IN id INT ` 为空，无 `DEFAULT`；`DEFAULT` 后表达式为空；`DEFAULT 0, ` 后可继续下一参数（已纳入回归） |
| `FOR` 循环 | `FOR var IN range DO ... END FOR` | 存储程序体内不识别 `FOR`；`FOR i IN 1..10 DO ` 可继续语句（已纳入回归）；`END FOR ` 后为空 |
| 匿名块 | `BEGIN NOT ATOMIC ... END` | `BEGIN NOT ATOMIC ` 为空；`BEGIN NOT ATOMIC SELECT 1; END ` 错误提示 `IF/CASE/LOOP/REPEAT/WHILE` 关闭类型 |
| 系统版本表 | `CREATE TABLE ... WITH SYSTEM VERSIONING` | `WITH SYSTEM ` 提示 `VERSIONING`；`... WITH SYSTEM VERSIONING ` 被当成 CTE，提示 `AS` |
| 忽略索引 | `INDEX ... IGNORED/NOT IGNORED` | `ALTER INDEX idx ` 有 `VISIBLE/INVISIBLE/IGNORED`；`ALTER INDEX idx NOT ` 落入普通 ALTER TABLE 选项，缺 `IGNORED` |
| `ANALYZE FORMAT=JSON SELECT` | MariaDB `ANALYZE FORMAT=JSON SELECT ...` | `ANALYZE FORMAT=JSON ` 提示 `NO_WRITE_TO_BINLOG/LOCAL/TABLE` 而非 `SELECT`；`... SELECT * FROM users WHERE ` 未进入列上下文 |

### 5.2 MySQL 漏项（第 1–11 节）

对应断言：缺口在 `mysql_audit_known_gaps`（`#[ignore]`），已支持项在
`mysql_extra_query_dml_sweep_follows_syntax_doc` / `mysql_extra_ddl_sweep_follows_syntax_doc` /
`mysql_extra_program_admin_sweep_follows_syntax_doc`。

| 类别 | 输入 SQL | 文档依据 / 问题 |
| --- | --- | --- |
| 表选项首层列表不完整 | `CREATE TABLE users (id INT) ` | 第 5.2 节表选项共 ~28 项，当前只给出 11 项（缺 `KEY_BLOCK_SIZE`、`COMPRESSION`、`DATA DIRECTORY`、`INDEX DIRECTORY`、`ENCRYPTION`、`STATS_AUTO_RECALC`、`STATS_PERSISTENT`、`STATS_SAMPLE_PAGES`、`AVG_ROW_LENGTH`、`MAX_ROWS`、`MIN_ROWS`、`PACK_KEYS`、`DELAY_KEY_WRITE`、`CHECKSUM`、`INSERT_METHOD`、`UNION`、`TABLESPACE`、`ENGINE_ATTRIBUTE`、`SECONDARY_ENGINE_ATTRIBUTE` 等）；输入任一表选项后才出现完整列表 |
| 表选项值域 | `PACK_KEYS = `、`CHECKSUM = `、`INSERT_METHOD = `、`STATS_PERSISTENT = ` | 已实现并有回归测试（`DEFAULT/0/1`、`0/1`、`NO/FIRST/LAST` 等） |
| 表选项值域（缺口） | `COMPRESSION = `、`DELAY_KEY_WRITE = `、`STATS_SAMPLE_PAGES = ` | `COMPRESSION` 应为 `'ZLIB'/'LZ4'/'NONE'`，`DELAY_KEY_WRITE` 应为 `0/1`，`STATS_SAMPLE_PAGES` 应含 `DEFAULT`；当前均为空 |
| 子分区定义后 | `... SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 ` | 返回表达式函数，而非分区定义选项 |
| ALTER TABLE 已完成选项尾部 | `ALTER TABLE users DISCARD TABLESPACE `、`IMPORT TABLESPACE `、`SECONDARY_LOAD `、`SECONDARY_UNLOAD ` | 落入普通 `ALTER TABLE` 选项（返回 `ADD/DROP/...`），应无建议或结束 |
| ALTER TABLE 其它已实现入口 | `ALTER TABLE users ADD CONSTRAINT pk PRIMARY KEY (`、`DROP CONSTRAINT `、`RENAME COLUMN ... TO name2 `、`SECONDARY_ENGINE = `、`FORCE ` | 已支持并纳入 `mysql_audit_supported_features_follow_syntax_doc` 回归 |
| IMPORT / CLONE | `IMPORT TABLE users `、`CLONE ` | 第 2 节列出 `IMPORT TABLE`、`CLONE`；前者在表名后返回表名列表而非 `FROM`，后者无 `LOCAL`/`INSTANCE` 建议；`IMPORT TABLE users FROM ` 当前返回空（文件名为字符串） |
| 列权限列表 | `GRANT SELECT (id, ` | 第 5.9 节 `priv_type (column_list)`；当前为空 |
| SHOW 事件日志 | `SHOW BINLOG EVENTS `、`SHOW RELAYLOG EVENTS ` | 第 9.1 节支持 `IN/FROM/LIMIT`，当前全为空 |
| SHOW 列清单库限定 | `SHOW FULL COLUMNS FROM users ` | 第 9.1 节 `SHOW [EXTENDED] [FULL] {COLUMNS|FIELDS} FROM tbl [{FROM|IN} db] [LIKE|WHERE]`；当前只给 `LIKE/WHERE`，缺 `FROM/IN` |
| 视图头组合 | `CREATE OR REPLACE ALGORITHM = MERGE `、`ALTER ALGORITHM = MERGE `、`CREATE DEFINER = CURRENT_USER `（仅在 VIEW 路径） | 已支持并有回归测试；`CREATE DEFINER = CURRENT_USER PROCEDURE p () ` 见第 3.1 节缺口 |
| 事件与存储程序 | `CREATE EVENT ... ON SCHEDULE EVERY 1 `（16 个 interval 单位）、`ALTER EVENT ev `、`CREATE PROCEDURE p() NO ` | interval 单位已补全 16 项并有回归测试；`ALTER EVENT`/例程特性组合已纳入回归 |
| 事件选项尾部（缺口） | `CREATE EVENT ... ENABLE `、`CREATE EVENT ... DISABLE `、`ALTER EVENT ev ENABLE ` | 第 5.8 节 `ENABLE/DISABLE` 后应可继续 `COMMENT`/`DO`（`ON REPLICA` 仅用于 `DISABLE ON REPLICA`）；当前只给 `ON/REPLICA` |
| 杂项管理 | `EXPLAIN REPLACE INTO users (`、`EXPLAIN TABLE `、`FLUSH NO_WRITE_TO_BINLOG `、`FLUSH LOCAL `、`CHANGE MASTER TO `、`DROP VIEW users ` | 已支持并有回归测试；`IMPORT TABLE users FROM ` 返回空（文件路径字面量） |
| 表达式/子查询 | `WHERE id IN (`、`WHERE id = ANY (`、`SELECT (SELECT ` | 非 EXISTS 的子查询开头不提示 `SELECT`（EXISTS 有专门状态）；当前标量子查询/IN/ANY 均返回列与函数候选，缺 `SELECT` |
| 临时/连接表 | `SELECT * FROM (users JOIN orders ON ...) WHERE `、`SELECT * FROM { OJ ... } WHERE ` | 能给出列但子句被归为 `select`，应识别为 `where` 子句（文档 3.2 括号表引用/ODBC 转义） |
| GROUP BY ROLLUP 尾随子句 | `SELECT * FROM users GROUP BY id WITH ROLLUP ` | 已给出 `ORDER BY/LIMIT/WINDOW`，缺 `HAVING`（第 3.1 节 `GROUP BY ... WITH ROLLUP [HAVING ...]`） |
| 窗口 ORDER BY 与帧 | `WINDOW w AS (ORDER BY id `、`ROW_NUMBER() OVER (ORDER BY id ` | 第 3.1 节窗口 `ORDER BY ... [frame]`；排序列后缺 `ASC/DESC/ROWS/RANGE`，仍返回列/函数 |
| UPDATE 修饰符 | `UPDATE LOW_PRIORITY users SET `、`UPDATE IGNORE users SET ` | 第 4.3 节单表修饰符后 `SET` 应补全列名；当前仅给表名/函数（组合 `LOW_PRIORITY IGNORE` 见 3.1 G06） |
| LOAD XML 行标识后 | `LOAD XML ... ROWS IDENTIFIED BY '<x>' ` | 第 4.5 节后接 `[ ( col_list ) ] [ SET ... ]`；当前回落为 LOAD DATA 选项（含 `REPLACE/IGNORE/INTO/FIELDS`），缺 `(` |
| 控制流循环结束后续接 | `END LOOP `、`END WHILE `、`END REPEAT ` | 第 5.6/11 节循环结束后应继续外层语句体；当前分别为空或表达式函数 |
| STOP REPLICA | `STOP REPLICA ` | 第 2/9 节列出 `START/STOP REPLICA`；`START REPLICA` 已支持，`STOP REPLICA ` 为空，缺 `IO_THREAD/SQL_THREAD` |
| 其它已补回归 | `SELECT HIGH_PRIORITY/SQL_NO_CACHE/SQL_CALC_FOUND_ROWS`、`CREATE DATABASE/SCHEMA` 选项、`CREATE INDEX` 选项尾部、`ALTER INSTANCE ROTATE/RELOAD/DISABLE`、`EXPLAIN FORMAT=TREE/ANALYZE`、`SHOW EVENTS/TRIGGERS/...`、`ANALYZE/CHECK/OPTIMIZE/REPAIR` 选项等 | 已支持并纳入上述三个 extra 回归测试 |

### 5.3 MSSQL 漏项（第 1–11 节）

对应断言：缺口在 `mssql_audit_known_gaps`（`#[ignore]`），已支持项在
`mssql_extra_supported_syntax_follows_syntax_doc`。

| 类别 | 输入 SQL | 文档依据 / 问题 |
| --- | --- | --- |
| 2022 `WINDOW` 子句 | `SELECT * FROM dbo.users WINDOW w AS (` / `... PARTITION BY ` | 第 3.1 节 `WINDOW window_name AS ( ... )`；当前落入 `from` 返回表名 |
| PIVOT / UNPIVOT | `SELECT * FROM dbo.users UNPIVOT (`、`UNPIVOT (val FOR col IN (id, name)) `、`... AS pvt WHERE pvt.`、`PIVOT (...) AS pvt WHERE pvt.` | 第 3.3 节；`UNPIVOT (` 与 `PIVOT (... FOR ` 起始列已支持（回归）；`UNPIVOT` 结束后回落到 `from`，PIVOT/UNPIVOT 别名列不推导 |
| `FOR SYSTEM_TIME` 尾部 | `FOR SYSTEM_TIME AS OF '2020-01-01' `、`BETWEEN ... AND '2021-01-01' `、`ALL `、`CONTAINED IN (...)` | 第 3.3 节；AS OF/BETWEEN 字面量之后无 `WHERE/JOIN/ORDER BY` 延续（加 `WHERE` 后才恢复）；ALL 与 CONTAINED IN 完成后为空 |
| 表值函数/外部表源 | `OPENJSON(@json) WITH (`、`OPENROWSET(`、`OPENQUERY(`、别名 `OPENJSON(@json) AS j WHERE j.` | 第 3.1/3.3 节；括号内落入 `from` 返回表名或空，别名列无推导（默认 key/value/type 未提供） |
| `FOR XML/JSON` 选项顺序 | `FOR XML PATH ('row'), ROOT ('root') ...`、`FOR XML AUTO, ROOT ('x') `、`FOR XML RAW, ELEMENTS XSINIL, `、`FOR JSON PATH, ROOT (`、`FOR JSON PATH, INCLUDE_NULL_VALUES `、`FOR JSON PATH, WITHOUT_ARRAY_WRAPPER, INCLUDE_NULL_VALUES ` | 第 3.5 节选项任意组合；逗号后第二个选项或尾随选项结束后即回落到 `from` 返回表名 |
| 查询/表源尾部 | `TABLESAMPLE (10 PERCENT) `、`SELECT * INTO #tmp `、`SELECT * FROM dbo.users INTO #tmp ` | 第 3.3/3.1 节；TABLESAMPLE 后返回表名而非 `JOIN/WHERE`，INTO 目标后仍返回表名 |
| `TOP ... WITH TIES`、`CASE WHEN`、`GROUP BY ... WITH ROLLUP/CUBE` | 见第 3.2 节 MS-G03/G04/G05；补充 `SELECT TOP (10) PERCENT WITH TIES `、`GROUP BY id WITH CUBE `、`GROUP BY GROUPING SETS (...)` 完整闭合后 | 第 3.1/3.4 节；WITH TIES 后仍为通用关键字，CUBE/ROLLUP 后无 `HAVING/ORDER BY` |
| INLINE 索引/约束尾部 | `CREATE TABLE dbo.t (id INT, INDEX ix (id) `、`... PRIMARY KEY (id) `、`... UNIQUE (id) `、`... PRIMARY KEY (id) WITH (ONLINE = ON) `、`ALTER TABLE ... ADD [CONSTRAINT pk] PRIMARY KEY CLUSTERED (id) `、`... FOREIGN KEY ... REFERENCES ... (id) ` | 第 5.2/5.3 节；索引/主键/唯一约束结束后缺后续 `WITH/ON` 选项或 `ON DELETE/UPDATE`，`ALTER TABLE ADD ...` 约束结束后为空 |
| 列/表定义尾部 | `CREATE TABLE dbo.t (id INT NOT FOR `、`... IDENTITY(1,1) NOT FOR `、`ALTER TABLE ... ADD PERIOD FOR `、`ALTER TABLE ... DROP COLUMN name WITH (ONLINE = `、`ALTER TABLE ... ALTER COLUMN ... MASKED WITH (`、`... ENCRYPTED WITH (ENCRYPTION_TYPE/ALGORITHM = ...)` | 第 5.2/5.3 节；分别缺 `REPLICATION`、`SYSTEM_TIME`、`ON/OFF`、`FUNCTION`、加密类型/算法值（部分已记录 MS-G13） |
| DML 缺口 | `INSERT INTO dbo.users WITH (TABLOCK) `、`INSERT ... OUTPUT INSERTED.id INTO @t (`、`INSERT ... OUTPUT ... INTO @t `、`INSERT BULK dbo.users (`、`INSERT ... WITH (TABLOCK) (`、`INSERT ... VALUES (1), `、`UPDATE ... .WRITE(`、`MERGE ... ON ... `、`MERGE ... WHEN MATCHED THEN UPDATE SET ... ` | 第 4.1–4.4 节；分别返回空、表名列表、通用 `insert` 关键字、表名、`set` 列表、`on` 表达式而非 `WHEN/OUTPUT/OPTION`；多行 VALUES 逗号后缺 `(` |
| 变量/控制流 | `DECLARE @a INT = 1, @b INT = `、`IF 1 = 1 `、`WHILE 1 = 1 `、`BEGIN CATCH ... SELECT ... WHERE ` | 第 8 节；初始化表达式后返回 `declare` 关键字，不带 BEGIN 的 IF/WHILE 体未进入 `mssql-statement-start`（返回表达式函数/通用关键字），CATCH 内 WHERE 未补列（已记录 MS-G17） |
| `EXEC` | `EXEC (N'SELECT 1') `、`EXEC dbo.sp_test WITH RESULT SETS (` | 第 8/5.6 节；动态 SQL 字符串后被当成过程名补全流程，RESULT SETS 括号内落入通用 `with` 关键字 |
| 权限 | `GRANT ... WITH GRANT OPTION `（SCHEMA/OBJECT）、`GRANT SELECT ON USER::` / `ROLE::` / `SERVER::` | 第 5.9 节；`WITH GRANT OPTION` 后缺 `AS`，非 OBJECT/DATABASE/SCHEMA 安全对象类型无候选；`AS` 后主体候选正常 |
| 其它 DDL | `CREATE LOGIN l1 FROM WINDOWS ` / `... WITH `、`CREATE LOGIN l WITH PASSWORD = 'x' `、`CHECK_POLICY/CHECK_EXPIRATION/DEFAULT_DATABASE = `、`CREATE VIEW ... WITH SCHEMABINDING, ENCRYPTION, `、`CREATE ENDPOINT `、`ALTER TABLE ... SWITCH PARTITION 1 TO ... PARTITION 1 `、`ALTER INDEX ... REORGANIZE PARTITION = ALL `、`DROP ... IF ` | 第 5.3/5.5/5.8 节；LOGIN 选项/尾随 `WITH` 为空，VIEW 选项逗号续项缺 `AS`，ENDPOINT 落入通用 `create` 关键字，SWITCH/REORGANIZE 尾部缺 `WITH`，`DROP ... IF` 缺 `EXISTS`（已记录 MS-G18） |
| 提示/管理选项尾部 | `DBCC CHECKDB (app) WITH NO_INFOMSGS, `、`RAISERROR (...) WITH `、`OPTION (MAXDOP `、`OPTION (OPTIMIZE FOR (@id = 1, ` | 第 6/8/9 节；部分参数列表为空（DBCC/RAISERROR 逗号续项不提示），`OPTIMIZE FOR` 逗号后续变量/参数待产品确认 |
| `CREATE OR ALTER` 范围 | `CREATE OR ALTER ` | 第 5.5/5.6/5.7 节仅 VIEW/PROC/FUNCTION/TRIGGER 可用；当前候选包含 TABLE/INDEX/DATABASE/USER/ROLE/LOGIN/SEQUENCE 等对象，存在误报 |
| 其它已补回归 | `UNPIVOT (`、`PIVOT (... FOR `、`SUM/...`、计算列 `AS expr` 后续、`FILESTREAM_ON`、`HISTORY_RETENTION_PERIOD = 1`、`DECLARE @t TABLE (id INT [,...])`、`ALTER TABLE ... ADD COLUMN ... NOT NULL`、`ALTER COLUMN ... ADD/DROP ROWGUIDCOL/PERSISTED`、`SYSTEM_VERSIONING = ON (HISTORY_TABLE = ..., ...)`、`ALTER INDEX ... SET (...)`、`CREATE VIEW (cols) AS`、`ALTER/DROP VIEW`、`DROP TABLE IF EXISTS`、`CREATE PROCEDURE @param = default`、`CREATE TRIGGER ... AFTER INSERT, ...`、`DELETE ... OUTPUT` 等 | 已支持并纳入 `mssql_extra_supported_syntax_follows_syntax_doc` 回归 |

---

## 6. 第二轮逐节审计：仍未写入前文的遗漏项（2026-12-18）

> 方法：逐节对照 `prd/MySQL_SYNTAX.md`（§1–§12）与 `prd/MSSQL_SYNTAX.md`（§1–§11），对前五节未出现的语法位置用与 sweep 夹具相同的 `Catalog` 直接调用 `CompletionEngine` / `extract_completion_context` 探测（2026-12-18），再按「已支持」「已知缺口」分类。
> 新增回归/缺口测试：
> - MySQL：`crates/dbcraft-sql/tests/mysql_syntax_sweep.rs` 的 `mysql_second_audit_supported_features`、`mariadb_second_audit_supported_features`、`mysql_second_audit_known_gaps`（`#[ignore]`）、`mariadb_second_audit_known_gaps`（`#[ignore]`）
> - MSSQL：`crates/dbcraft-sql/tests/mssql_syntax_sweep.rs` 的 `mssql_second_audit_supported_features`、`mssql_second_audit_known_gaps`（`#[ignore]`）
> 探测脚本为临时文件，已删除。

### 6.1 MySQL / MariaDB 新增缺口（`#[ignore]`）

| ID | 输入 SQL（光标末尾） | 文档依据 / 期望 | 当前表现 |
| --- | --- | --- | --- |
| MY-R2-G01 | `SELECT * FROM users WHERE `；`SELECT * FROM users GROUP BY `；`SELECT * FROM users ORDER BY `；`SELECT * FROM users HAVING `；以及各关键字另起一行（`\nWHERE ` 等）、`SELECT * FROM users # c\nWHERE ` | §3.1/§1.2：空子句关键字应分别进入 `where` / `group by` / `order by` / `having` 列上下文 | 全部落入 `select`，候选混入 `ALL/DISTINCT/INTO/DISTINCTROW/HIGH_PRIORITY/SQL_BIG_RESULT/...` 等 SELECT 修饰词（列名虽仍在 200 条中） |
| MY-R2-G01b | `WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE `；`CREATE TABLE users AS SELECT * FROM users WHERE `；`CREATE [DEFINER = 'u'@'h'] VIEW v AS SELECT * FROM users WHERE `；`ALTER VIEW v AS SELECT * FROM users WHERE `；`DESC SELECT * FROM users WHERE ` | §3.1/§5.2/§5.5/§9.2：嵌入的 SELECT 的 WHERE 应识别为 `where` | 同样回落 `select` 并混入修饰词；`WHERE cte.` 列限定仍可用 |
| MY-R2-G02 | `INSERT INTO users (id, name) VALUES (1, 'a') `；`INSERT INTO users SET id = 1 `（`Dialect::MySql`） | §12：MySQL 8.x 不支持 `RETURNING`（仅 MariaDB 10.5+ 支持） | 候选包含 `RETURNING`；既有测试 `mysql_dml_and_load_data_completion_follow_prd`（`mysql_syntax_completion.rs` 约第 272 行）也断言了 `RETURNING`，与文档 §12 冲突，修复时需同步改正该测试 |
| MY-R2-G03 | `UPDATE users SET id = 1 WHERE id = 1 ORDER BY `；`UPDATE users SET id = 1 ORDER BY ` | §4.3：`UPDATE ... [ORDER BY ...] [LIMIT]`，`ORDER BY` 后应补列名 | 返回 `mysql-dml-order-tail`：`ASC, DESC, LIMIT`，没有列名（`WHERE` 条件写在 `ORDER BY` 前也同样） |
| MY-R2-G04 | `UPDATE users PARTITION (p0) SET ` | §4.3：`SET assignment_list` 只应给列/表达式 | 列名可用，但列表混入 `PARTITION` 关键字噪音 |
| MY-R2-G05 | `INSERT INTO users (id) VALUES (1) ON DUPLICATE KEY UPDATE name = VALUES(` | §4.1：旧式 `VALUES(col)` 仍可用，应补目标表列名 | 落入 `mysql-value-expression`，只给函数/表达式，没有列名 |
| MY-R2-G06 | `SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.` | §3.2：`table_subquery [ [ AS ] alias ] [ ( column_alias [,...n] ) ]`，列别名应重命名派生列 | 返回源列 `id, name`，而不是 `a, b` |
| MY-R2-G07 | `CREATE DEFINER = CURRENT_USER FUNCTION f(a INT) RETURNS INT `；`CREATE DEFINER = CURRENT_USER TRIGGER trg AFTER DELETE ON users FOR EACH ROW `；`CREATE DEFINER = CURRENT_USER EVENT ev ON SCHEDULE EVERY 1 DAY ` | §5.6/§5.7/§5.8：`DEFINER` 可用于 PROCEDURE / FUNCTION / TRIGGER / EVENT | 仅 PROCEDURE 被 §3.1 的 MY-G03 记录；FUNCTION 回落通用 `create` 关键字列表，TRIGGER/EVENT 落入 `on` 表达式候选（无 `FOR EACH ROW`/事件体/`ON COMPLETION`/`DO` 等状态） |
| MY-R2-G08 | `CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE `；`... DECLARE v CURSOR INSENSITIVE SCROLL FOR SELECT * FROM users WHERE ` | §5.6：`DECLARE ... [ INSENSITIVE ] [ SCROLL ] CURSOR FOR select_statement` | 返回 `mysql-declare-cursor-for` 且仅候选 `FOR`（即使已输入 `SCROLL FOR SELECT ... WHERE`） |
| MY-R2-G09 | `SELECT * FROM users WHERE id NOT IN (`；`... id = ALL (`；`... id = SOME (`；`UPDATE users SET id = (SELECT ` | §3.1/§4.3：非 EXISTS 子查询应提示 `SELECT`/`WITH` 等（§5.2 只列了 `IN (`/`= ANY (`/`SELECT (SELECT`） | 前三个返回 `where` 的列与函数（无 `SELECT`）；`SET id = (SELECT ` 返回 `select` 修饰词噪音，无 `SELECT` |
| MY-R2-G10 | `CREATE INDEX ix ON users (id ` | §5.4：`key_part: col_name [(sub_part)] [ASC / DESC]` | 只返回表列（`id/name/email/addtime/status`），没有 `ASC`/`DESC`；仅 `(name(10) ` 前缀长度用例（MY-C53）已验证 ASC/DESC |
| MY-R2-G11 | `ALTER TABLE users CHARACTER SET ` | §5.3：`[DEFAULT] CHARACTER SET [=] charset_name` 应补字符集 | 返回 `mysql-alter-table-tail` 通用操作列表（`ADD/DROP/MODIFY/...`），无字符集；带 `DEFAULT ... =` 的写法正常 |
| MY-R2-G12 | `GRANT SELECT ON FUNCTION app.` | §5.9：`priv_level: ... / db_name.routine_name` + `object_type FUNCTION` | 虽包含 `fn_total`，但混入 `orders/users/v_users` 等表/视图候选（`PROCEDURE app.` 正常，只给 `sp_rebuild`） |
| MY-R2-G13 | `INSERT INTO users (id) SELECT id FROM users `（`Dialect::MariaDb`） | §12：MariaDB `INSERT ... RETURNING` | 缺少 `RETURNING`；VALUES 形式正常，SET 形式也有 `RETURNING`（§5.1 只记录了 VALUES/REPLACE/DELETE） |

补充说明：

- MY-R2-G01 与 §5.2 的「子查询/换行」无关，是 MySQL 子句分发在**子句关键字后面为空**时的统一回落（`query_tail_clause` 对空 tail 返回 `None`，最终落到 `select`），因此单行 `SELECT * FROM users WHERE ` 也复现。
- MY-R2-G11 的对应单行/换行变体（如 `ALTER TABLE users CHARSET `）未逐条断言；修复时建议按同一状态覆盖。

### 6.2 MySQL / MariaDB 已支持但前文未记录的回归面

以下均已在探针中确认目前通过，并补入 `mysql_second_audit_supported_features` / `mariadb_second_audit_supported_features`：

| 类别 | 代表输入 / 断言 | 文档依据 |
| --- | --- | --- |
| SELECT 修饰词 | `SELECT ALL ` / `DISTINCTROW` / `SQL_SMALL_RESULT` / `SQL_BIG_RESULT` / `SQL_BUFFER_RESULT` / `STRAIGHT_JOIN` 后继续表达式/列 | §3.1 |
| 字符串/字面量/注释 | `N'x'`、`_utf8mb4'x'`、`0x1F`、`-- c\n`、`# c\n`、`/*!80000 WHERE ... */` 后列补全；`/*!80000 ... */` 尾进入 WHERE 尾部 | §1.2、§6 |
| 查询形态 | `VALUES ROW(1, `、`NOT EXISTS (`、`INTERSECT ALL ` / `EXCEPT DISTINCT ` 后 `SELECT`、`WITH cte (id,name) ... WHERE cte.`、`NATURAL [LEFT/RIGHT] JOIN` 尾、`STRAIGHT_JOIN` 尾、逗号连接 `users u, orders o WHERE` 列与别名 | §3.1、§3.2、§3.5 |
| DML 尾部 | `INSERT ... SET id = 1 ` 尾、`ON DUPLICATE KEY UPDATE name = ` 表达式、`UPDATE ... SET id = DEFAULT ` 尾、`DELETE ... WHERE ... ORDER BY ` 列、`UPDATE ... PARTITION (p0) SET` 列 | §4.1–§4.3 |
| 数据类型/列定义 | 类型补全含 `INTEGER/BOOL/BOOLEAN/SERIAL/DEC/NUMERIC/FIXED/REAL`；列级 `ON UPDATE` 外键动作、生成列 `VIRTUAL/STORED` | §1.3、§5.2 |
| 表约束/索引定义 | `PRIMARY KEY USING`、`UNIQUE INDEX`、外键 `MATCH` / `ON UPDATE`、`INDEX idx (id) ` 选项、`FULLTEXT ... WITH PARSER`、函数索引表达式、表选项值域（`ENGINE`、字符集/排序规则、`COMMENT`/`DATA DIRECTORY` 后续、`UNION = (...)`、`TABLESPACE`） | §5.2 |
| 分区 | `PARTITION BY LINEAR`、`KEY ALGORITHM = `、`RANGE COLUMNS (`、`LIST (`、`SUBPARTITION BY LINEAR`、`VALUES LESS THAN/IN` 表达式、分区选项（`ENGINE`/`COMMENT`）与逗号后 `PARTITION` | §5.2 |
| ALTER TABLE | `ALTER COLUMN ... SET/DROP`（`DEFAULT/VISIBLE/INVISIBLE`）、`ADD INDEX/KEY` 列与 `USING`、`ADD CONSTRAINT ... REFERENCES` 表/动作、`DROP INDEX/KEY/FOREIGN KEY` 名称、`CHANGE/MODIFY COLUMN` 旧列名、`CONVERT TO ... COLLATE`、`DEFAULT COLLATE/CHARACTER SET`、`COLLATE`、`ORDER BY` 列/方向/续列、`ALGORITHM/LOCK` 值、`ADD/DROP/REORGANIZE/EXCHANGE/ANALYZE PARTITION`、`REMOVE PARTITIONING`、`SECONDARY_ENGINE =` 尾 | §5.3 |
| CREATE/DROP INDEX | `CREATE INDEX ix USING ` / `USING BTREE ON `、`ON users (`、多列续列、`WITH PARSER` 名称、`ENGINE_ATTRIBUTE` / `KEY_BLOCK_SIZE` / `ALGORITHM` / `LOCK` 值后续、`DROP INDEX ... ON` 表与 `ALGORITHM/LOCK` 尾 | §5.4 |
| 视图 | `CREATE VIEW v ` 的 `AS/(`、`WITH CHECK/CASCADED/LOCAL`、`ALTER VIEW ... WITH LOCAL CHECK`、`DROP VIEW IF EXISTS` 视图名 | §5.5 |
| 存储程序 | 参数模式续写、`NO SQL` 尾、`DECLARE` 类型/`CURSOR`/`CONDITION`、`DEFAULT/COLLATE`、`CURSOR INSENSITIVE`、`CURSOR FOR` 后查询、`FETCH` 方向、`SIGNAL ... SET ... =` 表达式、`GET ... DIAGNOSTICS` 项、`IF ... THEN` 语句起始、`CASE x -> WHEN`、`ELSEIF` 表达式、`HANDLER FOR` 条件 | §5.6、§11 |
| 触发器/事件 | 触发器时机/事件/`ON`/`FOR EACH ROW`/`FOLLOWS`/`NEW.`/`OLD.`/多触发器；`DROP TRIGGER IF EXISTS`；事件 `ON SCHEDULE AT/EVERY`、`+ INTERVAL`、`STARTS/ENDS` 表达式、事件属性尾、`DISABLE ON REPLICA`、`DO` 语句起始、`DROP/SHOW CREATE EVENT` | §5.7、§5.8 |
| 账号/权限 | `CREATE USER` 认证选项尾/`IDENTIFIED BY`/`IDENTIFIED WITH` 插件、`ALTER USER ACCOUNT`/`REQUIRE SSL` 续项、`DROP ROLE IF EXISTS`、`SET DEFAULT ROLE`/`SET ROLE`/`ALL EXCEPT`、权限名列表、`ON TABLE/FUNCTION/PROCEDURE/*.*`、`TO ... WITH [GRANT/ADMIN] OPTION/AS`、`WITH ROLE`、`REVOKE ... CASCADE/RESTRICT`、`REVOKE ADMIN OPTION FOR`、`SET PASSWORD`、`SHOW CREATE USER`、`DROP/RENAME USER` 续项 | §5.9 |
| 其它 DDL/事务/SET/SHOW/EXPLAIN/维护 | `ALTER TABLESPACE`/`DROP TABLESPACE IF EXISTS`/`CREATE SERVER`/`ALTER SERVER`/`DROP SERVER IF EXISTS`/`LOGFILE GROUP`/`ALTER INSTANCE` 选项；`ROLLBACK TO SAVEPOINT`、`SET TRANSACTION ISOLATION LEVEL`、`START TRANSACTION` 特征、`LOCK TABLES`、`XA RECOVER`；`SET` 变量/作用域、`@@session.`、`@x :=`、`CHARACTER SET`、`sql_mode`/engine/gtid 值；`SHOW TABLES/COLUMNS/CREATE TABLE/PROCEDURE/USER/INDEX/TABLE STATUS/VARIABLES WHERE/GRANTS/TRIGGERS WHERE/ENGINE/PROFILE`；`EXPLAIN` 对象与 `FORMAT=`/`FOR CONNECTION`/`INSERT` 列、`DESC/DESCRIBE SELECT`；`ANALYZE/CHECK/OPTIMIZE/REPAIR TABLE PARTITION`、`FLUSH` 全选项、`KILL CONNECTION/QUERY`、`RESET` 对象、`PURGE BINARY LOGS TO/BEFORE` | §5.10、§7、§8、§9 |

> 注：`mysql_syntax_completion.rs` 另已覆盖本计划 §1–§4 未单独列出的词法/表达式/索引提示/LOAD DATA/HANDLER/例程与事务等基础回归；本表只列本次探针新确认、且前文未出现的项。

### 6.3 MSSQL 新增缺口（`#[ignore]`）

| ID | 输入 SQL（光标末尾） | 文档依据 / 期望 | 当前表现 |
| --- | --- | --- | --- |
| MS-R2-G01 | `SELECT * FROM dbo.users OPTION (EXPAND `；`(FORCE `；`(KEEP `；`(KEEPFIXED `；`(ROBUST ` | §6.2：多词查询提示第二关键字 `VIEWS` / `ORDER` / `PLAN` / `PLAN` / `PLAN` | 全部返回空（仅完整名称或逗号续写如 `FORCE ORDER, ` 可用；现有测试仅列完整提示名） |
| MS-R2-G02 | `WITH cte AS (`；`WITH cte (a, b) AS (`；`WITH cte AS (SELECT id FROM dbo.users) ` | §3.2：CTE 括号内是 `select_statement`；CTE 结束后应进入主体语句（`SELECT/INSERT/UPDATE/DELETE/MERGE`） | 前两者返回 `with` 的 200 条通用关键字；后者返回 `from` 表候选（`cte, dbo.orders, dbo.v_users, ...`） |
| MS-R2-G03 | `CREATE FUNCTION dbo.f () RETURNS INT WITH RETURNS NULL ON `；`... WITH CALLED ON ` | §5.6：`RETURNS NULL ON NULL INPUT` / `CALLED ON NULL INPUT` | 返回整个函数选项列表（`SCHEMABINDING/ENCRYPTION/...`），没有补全 `NULL INPUT` 的第二段 |
| MS-R2-G04 | `CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (` | §5.6：内联表值函数 `RETURN ( select_statement )` | 返回 `table` 候选（`dbo.orders/dbo.users/dbo.v_users/dbo...`），缺少 `SELECT`；既有 `mssql_extra_supported_syntax_follows_syntax_doc` 断言 `dbo.users/dbo.orders`，与文档不一致 |
| MS-R2-G05 | `CREATE FUNCTION dbo.f () RETURNS INT AS BEGIN RETURN `；`ALTER TABLE dbo.users ADD c AS ` | §5.6 标量函数 `RETURN scalar_expression`；§5.3 `ADD <computed_column_definition>` | 前者返回 `begin` 关键字噪音（`DISTRIBUTED/TRAN/TRANSACTION/...`）；后者返回 `mssql-column-options`（`NOT/NULL/DEFAULT/...`），而 `CREATE TABLE ... c AS ` 正常进入表达式 |
| MS-R2-G06 | `UPDATE STATISTICS dbo.users (` | §5.8：`UPDATE STATISTICS table_or_index_name [ ( index_name / ALL ) ]`，括号内应提示索引名与 `ALL` | 返回 `mssql-update-statistics-target`：`WITH, ALL`，缺 `PK_users/IX_users_email` |
| MS-R2-G07 | `CREATE XML INDEX xi ON dbo.users (name) USING XML INDEX ` | §5.4.4：`USING XML INDEX xml_index_name [ FOR ... ]` | 返回空；`... USING XML INDEX IX_users_email FOR ` 的 `VALUE/PATH/PROPERTY` 正常 |
| MS-R2-G08 | `ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ` | §5.4.5：`REORGANIZE [ PARTITION = { ALL / partition_number } ]` | 返回空（缺少 `ALL`；`ALTER INDEX ... REBUILD PARTITION = ` 能给出 `ALL`，`REORGANIZE PARTITION = ALL ` 后也可继续 `WITH`） |
| MS-R2-G09 | `CREATE PARTITION SCHEME ps AS PARTITION `；`... AS PARTITION pf TO `；`... AS PARTITION pf TO (PRIMARY ` | §5.8：`AS PARTITION pf TO ( filegroup [,...] )` | 三处均返回空（缺分区函数名/`(`/文件组续接；仅 `TO (` 与 `TO (PRIMARY, ` 可用） |
| MS-R2-G10 | `GRANT SELECT ON TYPE::` | §5.9：`class :: securable` 的 TYPE 类 | 返回空；§5.3 只记录了 USER/ROLE/SERVER 三类为空（`OBJECT/SCHEMA/DATABASE` 正常） |
| MS-R2-G11 | `DECLARE @a INT = `；`DECLARE @a INT, `；`DECLARE @a INT = 1, @b INT = `；`DECLARE @t ` | §8：变量声明可带默认值/多变量；§5.2 表变量 `DECLARE @t TABLE` | 前三个返回 `declare` 的 200 条通用关键字（无表达式/下一变量/类型）；`DECLARE @t ` 只返回标量数据类型列表（无 `TABLE`/`CURSOR`）；§3.2 的 MS-G14 只覆盖了 `@b ` 位置 |
| MS-R2-G12 | `IF 1 = 1 BEGIN `；`WHILE 1 = 1 BEGIN `；`BEGIN TRY SELECT 1; END TRY `；`IF 1 = 1 BEGIN SELECT 1; END ` | §8：`BEGIN...END` 块体、`END TRY` 后进入 `BEGIN CATCH`、`END` 后回到语句/尾部 | 前两者返回 `begin` 子句 200 条通用关键字（含 `DISTRIBUTED/TRAN/TRANSACTION`）；`END TRY ` / 完整 IF 块结束后返回空 clause + 函数噪音，无 `BEGIN CATCH`/后续语句 |
| MS-R2-G13 | `DELETE dbo.users `；`INSERT INTO dbo.users (id) VALUES (1) `；`INSERT ... VALUES (1), (2) `；`INSERT ... DEFAULT VALUES `；`INSERT INTO dbo.users (id) EXEC dbo.sp_test ` | §4.3：`DELETE [ TOP ] [ FROM ] object`；§4.1：值列表结束/DEFAULT VALUES 结束/EXEC 源尾部 | `DELETE dbo.users ` 返回 `delete` 通用关键字（无 `WHERE/OUTPUT/WITH`）；单行/多行 VALUES 完成及 `DEFAULT VALUES` 返回 `values` 200 条关键字噪音；`EXEC dbo.sp_test ` 尾返回 `into` 表候选 |
| MS-R2-G14 | `SELECT * FROM dbo.users GROUP BY id ` | §3.1/§3.4：`GROUP BY ... [WITH ROLLUP/CUBE]`，后接 `HAVING/ORDER BY/OPTION`，也可逗号续列 | 返回 `mssql-group-by-tail` 仅 `WITH`（不含 `HAVING/ORDER BY/OPTION`；`WITH ROLLUP/CUBE ` 后为空属于已记录的 MS-G03） |
| MS-R2-G15 | `ALTER TABLE dbo.users REBUILD PARTITION = ` | §5.3/§5.4.5：`PARTITION = { ALL / partition_number }` | 返回 `mssql-rebuild-with` 的 `WITH`（缺少 `ALL`）；`ALTER INDEX ... REBUILD PARTITION = ` 正常给出 `ALL` |
| MS-R2-G16 | `CREATE TABLE dbo.t (id INT, UNIQUE CLUSTERED (id) `；`CREATE TABLE dbo.t (id INT, INDEX ix CLUSTERED (id) ` | §5.2/§5.4：内联约束/索引后 `[ WITH (...) ] [ ON ... ]` | 两处返回空；§5.3 只记录了非 CLUSTERED 形式（`UNIQUE (id) ` / `INDEX ix (id) `）的缺口 |
| MS-R2-G17 | `SELECT @@` | §1.1：系统变量 `@@ROWCOUNT`、`@@IDENTITY`、`@@TRANCOUNT`、`@@ERROR`、`@@VERSION` 等 | 返回空，无系统变量候选（`SET @@` 在 MySQL 侧有对应实现，MSSQL 无） |
| MS-R2-G18 | `EXEC dbo.sp_test @a = `；`CREATE SCHEMA s AUTHORIZATION `；`CREATE USER u1 FOR LOGIN `；`DROP USER/ROLE/LOGIN/TYPE IF EXISTS ` | §5.6/§8 参数值表达式；§5.8 架构所有者/登录名与 DDL 对象候选 | 全部为空（`Catalog` 夹具也无 logins/principals 字段，属于表达式状态或元数据缺口；MS-A14 只记录了 `EXEC dbo.sp_test @id ` 为空） |
| MS-R2-G19 | `SELECT * FROM dbo.users FOR XML RAW (`；`... PATH ('row') ROOT (`；`... PATH ('row') ELEMENTS `；`ALTER TABLE dbo.users DROP COLUMN name ` | §3.5 `FOR XML` 子句尾部；§5.3 `DROP COLUMN ... [ WITH (ONLINE=...) ]` | FOR XML 三例均回落到 `from` 表候选（`dbo.orders/dbo.v_users/...`）；`DROP COLUMN name ` 返回 `mssql-drop-column-name`（列名+`IF`），未提示 `WITH`/续列 |

已由 §5.3 记录并在本次复核确认仍存在的相邻缺口（不重复计为新遗漏）：`ENCRYPTED WITH (ALGORITHM = ` 值为空、`ALTER COLUMN ... MASKED WITH (` 落入表选项、`ALTER TABLE ... ADD PERIOD FOR ` 为空、`CREATE TABLE ... INDEX ix (id) ` / `UNIQUE (id) ` 尾为空、`ALTER TABLE ... DROP COLUMN name WITH (ONLINE = `、`INSERT ... WITH (TABLOCK) `、`AUDIT/GRANT/SWITCH/ALTER INDEX` 多项尾部等。

### 6.4 MSSQL 已支持但前文未记录的回归面

以下均已在探针中确认目前通过，并补入 `mssql_second_audit_supported_features`：

| 类别 | 代表输入 / 断言 | 文档依据 |
| --- | --- | --- |
| 词法/标识符/字面量 | `[dbo].[users]`、`"dbo"."users"`、`N'x'`、`0x1F`、`--` 注释、嵌套 `/* */` 后 `WHERE` 列补全；`#tmp` / `##global` / `@t` 表源尾部（`JOIN/WHERE/GROUP BY/ORDER BY`） | §1.1、§1.2、§3.3 |
| SELECT/GROUP BY/ORDER BY/集合运算 | `ALL`/`DISTINCT`/`TOP`/`TOP PERCENT` 后表达式；`GROUP BY id,` 续列、`ROLLUP/CUBE (` 列；`ORDER BY col` 方向、`OFFSET`、`FETCH`、`ONLY`、续列；`UNION/UNION ALL/INTERSECT/EXCEPT` 后 `SELECT` 与集合 `ORDER BY` 列 | §3.1、§3.4 |
| JOIN/表提示/表值函数 | `LEFT/RIGHT/FULL JOIN ... ON` 列、`CROSS JOIN` 尾部；表提示全列表、`INDEX =/INDEX (` 索引与 `0`、`FORCESEEK (` 索引/列、`SPATIAL_WINDOW_MAX_CELLS =`、`NOLOCK,` 续项；`OPENJSON ... WITH (key ` 类型与别名尾部；逗号连接列 | §3.3、§6.1 |
| FOR XML/JSON/SYSTEM_TIME | `FOR XML RAW ('x') ` 选项、`FOR JSON PATH ` 选项、`FOR SYSTEM_TIME ` 五种模式 | §3.5 |
| 查询提示续写 | `HASH`/`LOOP`/`MERGE`/`CONCAT` 第二关键字、`OPTIMIZE FOR (@id =`、`OPTIMIZE FOR UNKNOWN,`、`USE HINT (` 名称、`DISABLE_OPTIMIZER_ROWGOAL,` | §6.2 |
| DML | `INSERT INTO tbl ` 尾（`VALUES/SELECT/DEFAULT/OUTPUT/WITH/EXEC`）、列清单续列、`OUTPUT` 伪表、`VALUES (DEFAULT,`、多行 `VALUES (1),`；`UPDATE SET @v =`、`OUTPUT`、`FROM ... JOIN ... WHERE`；`DELETE ... OUTPUT`；`MERGE` 各 `WHEN` 分支/`OUTPUT`/`HOLDLOCK`/`INSERT VALUES (`/`DEFAULT VALUES`；`TRUNCATE TABLE` 表与 `WITH` | §4.1–§4.5、§6.1 |
| 数据库/表/列定义 | `CREATE DATABASE` 全选项、`CONTAINMENT`/`CATALOG_COLLATION` 值、`ALTER DATABASE SET RECOVERY/PAGE_VERIFY`；列选项全列表、`MASKED WITH (`→`FUNCTION`、`IDENTITY`、`GENERATED ALWAYS AS ROW`、`ENCRYPTED WITH (` 选项与 `ENCRYPTION_TYPE` 值、计算列表达式、`PRIMARY KEY/UNIQUE` 聚集类型、外键引用与 `ON UPDATE` 动作、`DEFAULT ... FOR`；表选项全列表与 `MEMORY_OPTIMIZED/DURABILITY/LOCK_ESCALATION/SYSTEM_VERSIONING` 子选项及保留期、`ON/TEXTIMAGE_ON/FILESTREAM_ON`、`XML_COMPRESSION` | §5.1–§5.3 |
| ALTER TABLE | 操作总列表、`WITH CHECK/NOCHECK`、`ALTER COLUMN` 类型/排序规则、`ADD` 约束种类、`ADD PRIMARY KEY` 聚集类型、列选项、`DROP COLUMN/CONSTRAINT/PERIOD`、`CHECK/NOCHECK CONSTRAINT`、`ENABLE/DISABLE [TRIGGER/CHANGE_*]`、`SET (LOCK_ESCALATION/SYSTEM_VERSIONING/DATA_COMPRESSION)`、`SWITCH PARTITION ... TO`、`REBUILD [WITH/PARTITION=ALL]` | §5.3 |
| 索引/视图/例程/触发器/其它 DDL/权限 | 索引选项及值域、`INCLUDE`、过滤 `WHERE`、存储 `ON/FILESTREAM_ON`、聚集/非聚集列存储、XML 索引 `USING ... FOR`、空间索引网格/选项、`DROP/ALTER INDEX` 各阶段、`WAIT_AT_LOW_PRIORITY`、`LOB_COMPACTION`；视图/过程/函数参数与 `WITH` 选项、`EXEC ... WITH RECOMPILE/RESULT SETS`、DDL/LOGON 触发器；`SCHEMA/USER DEFAULT_SCHEMA/LOGIN/SEQUENCE/SYNONYM/TYPE/STATISTICS/PARTITION FUNCTION/SCHEME`；`GRANT/DENY/REVOKE` 权限名、安全对象类、主体与 `CASCADE/AS` | §5.4–§5.9 |
| 事务/SET/变量/控制流/管理 | `BEGIN/COMMIT/ROLLBACK/SAVE/DISTRIBUTED` 与 `DELAYED_DURABILITY`、隔离级别；`SET` 全部选项及 `DATEFORMAT/DATEFIRST/LANGUAGE/DEADLOCK_PRIORITY/STATISTICS/IDENTITY_INSERT` 值；`@var=` 表达式、游标声明/`FOR SELECT`、`DECLARE @t TABLE (`、`FETCH`、`TRY/CATCH`、`WAITFOR`、`PRINT`；`BACKUP/RESTORE ... WITH` 选项、`KILL ... WITH STATUSONLY`、`SHUTDOWN NOWAIT`、`RECONFIGURE OVERRIDE`、`DBCC` 命令/`WITH` 选项、`BULK INSERT ... WITH (` 选项 | §5.10、§6.5–§6.6、§7–§9 |

### 6.5 与既有测试的冲突/维护提示

1. `mysql_syntax_completion.rs::mysql_dml_and_load_data_completion_follow_prd` 断言 MySQL 方言 `INSERT ... VALUES (...) ` 含 `RETURNING`，与 `MySQL_SYNTAX.md` §12 冲突（应仅在 MariaDB 出现）；修复 MY-R2-G02 时需改为 `assert_absent`（或仅在 `Dialect::MariaDb` 断言）。
2. `mssql_syntax_sweep.rs::mssql_extra_supported_syntax_follows_syntax_doc` 断言 `CREATE FUNCTION ... RETURNS TABLE AS RETURN (` 后出现 `dbo.users/dbo.orders`，与 `MSSQL_SYNTAX.md` §5.6 的 `RETURN ( select_statement )` 冲突；修复 MS-R2-G04 时需改为断言 `SELECT`。
3. §5.2 的「窗口 ORDER BY 与帧」、`SELECT * FROM (users JOIN orders ...) WHERE`、`FOR XML/FOR JSON` 等行仍有效；本次补充的 `SELECT * FROM users # c\nWHERE ` 与 MY-R2-G01 属于同一类空子句回落，修复时一并覆盖。
4. 建议修复顺序：先处理影响日常位置的 MY-R2-G01 / MY-R2-G03 / MY-R2-G11、MS-R2-G02 / MS-R2-G13 / MS-R2-G14；它们都会让常规输入产生大量无关关键字或丢失列/语句候选。

---

## 7. 第三轮逐节审计：新增缺口与回归面（2026-12-18）

> 方法：再次逐节对照 `prd/MySQL_SYNTAX.md`（§1–§12）与 `prd/MSSQL_SYNTAX.md`（§1–§11），补查前两节未覆到的语句尾部、分号/块闭包后的位置、MariaDB 序列语句族、MSSQL 系统目录/伪表/触发器体与存储目标尾随；所有新增输入都用与 sweep 夹具相同的 `Catalog` 实测后分为「已支持」「已知缺口」。
> 新增测试：
> - MySQL：`crates/dbcraft-sql/tests/mysql_syntax_sweep.rs` 的 `mysql_third_audit_supported_features`、`mariadb_third_audit_supported_features`、`mysql_third_audit_known_gaps`（`#[ignore]`）、`mariadb_third_audit_known_gaps`（`#[ignore]`）
> - MSSQL：`crates/dbcraft-sql/tests/mssql_syntax_sweep.rs` 的 `mssql_third_audit_supported_features`、`mssql_third_audit_known_gaps`（`#[ignore]`）

### 7.1 MySQL / MariaDB 第三轮新增缺口（`#[ignore]`）

| ID | 输入 SQL（光标末尾） | 文档依据 / 期望 | 当前表现 |
| --- | --- | --- | --- |
| MY-R3-G01 | `SELECT id INTO @a `；`SELECT id INTO @a FROM users WHERE ` | §3.1 `SELECT ... INTO @var` 可放在 `FROM` 前：应可继续 `FROM`，进入 FROM 后 WHERE 应补列 | 两处均为 `mysql-no-suggest`，空列表 |
| MY-R3-G02 | `CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ` | §5.8 `schedule: AT timestamp [ + INTERVAL interval ] ...`，`DO event_body` 后应进入事件体语句起始（`SELECT`/`BEGIN` 等） | 仍停留在 `mysql-interval-unit`，返回 20 个时间单位（不带 `+ INTERVAL` 的 `AT CURRENT_TIMESTAMP DO ` 与 `EVERY 1 DAY DO ` 正常） |
| MY-R3-G03 | `CREATE SPATIAL REFERENCE SYSTEM 9999 `（及 `DROP SPATIAL REFERENCE SYSTEM ...`） | §2/§5.10 `CREATE SPATIAL REFERENCE SYSTEM srid ...`：srid 后应补 `NAME`、`DEFINITION` 等子句 | `mysql-no-suggest`，空列表；该语句族没有补全状态 |
| MY-R3-G04 | `ALTER TABLE users DROP name ` | §5.3 `DROP [COLUMN] col_name`（省略 `COLUMN` 合法）：列名完成后应回到 alter 选项尾（`ADD`/`DROP` 等） | 分类为 `mysql-alter-table-column-name`，返回 `addtime/email/id/name/status` 列名（`DROP COLUMN name ` 正常） |
| MY-R3-G05 | `ALTER TABLE users COMMENT = 'x' ` | §5.3 表选项 `COMMENT [=] 'string'`，完成后应继续后续 alter 选项（同 `ENGINE = InnoDB `） | 分类为 `mysql-string-value`，空列表 |
| MY-R3-G06 | `ALTER TABLE users ALTER COLUMN name SET DEFAULT 'x' ` | §5.3 `ALTER [COLUMN] col_name SET DEFAULT { literal \| (expr) }`：字面量后应回到 alter 选项尾 | 仍为 `mysql-expression`，给出列与函数候选（含 `addtime`、`ABS`）；带括号 `SET DEFAULT (1) ` 正常 |
| MY-R3-G07 | `ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ` | §5.3 `CONVERT TO CHARACTER SET ... [COLLATE ...]`，之后应可继续其它 alter_option | 分类为 `mysql-convert-tail`，仅给 `COLLATE`，缺 `ADD`/`DROP` 等尾随选项（带 `COLLATE ... ` 后正常） |
| MY-R3-G08 | `ALTER TABLE users ADD (age INT, b INT) ` | §5.3 `ADD [COLUMN] ( col_def [,...n] )`：多列括号形式闭合后应回到 alter 选项尾 | 仍给 `mysql-alter-column-options`（`NOT/FIRST/NULL/AFTER/DEFAULT/...`）；`ADD COLUMN (age INT, ` 为空 |
| MY-R3-G09 | `LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ` | §4.5 `IGNORE number LINES` 之后仅余 `( col_list )`、`SET`：不应再建议已过去的 `REPLACE/IGNORE/INTO/CHARACTER SET/FIELDS/LINES/ROWS/PARTITION` | 返回 `mysql-load-tail` 10 项，仍含 `REPLACE/IGNORE/INTO/FIELDS/COLUMNS/LINES/ROWS/PARTITION/SET`（`FIELDS TERMINATED BY ',' ` 正常） |
| MY-R3-G10 | `CREATE TABLE users (id INT) PARTITION BY RANGE (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 VALUES LESS THAN (10) (SUBPARTITION s0 ` | §5.2 分区/子分区定义后应补分区选项（`ENGINE`、`COMMENT`、`DATA DIRECTORY`、`MAX_ROWS`、`TABLESPACE` 等） | 分类为 `mysql-partition-item-start`，仅给 `PARTITION` |
| MY-R3-G11 | `CREATE PROCEDURE p() BEGIN INSERT INTO users (` | §5.6/§11 存储程序体中的 `INSERT` 列清单应补目标表列名 | 分类为 `into`，只给表/库候选（顶层 `INSERT INTO users (` 正常） |
| MY-R3-G12 | `CREATE PROCEDURE p() BEGIN SELECT 1; `；`CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ` | §5.6/§11 复合语句体：分号或块结束后应回到程序语句起始（`SELECT`/`SET`/`DECLARE` / `END` 等） | 空 clause，返回 200 项表达式函数/关键字噪音，无语句起始上下文（`SELECT`/`SET` 缺失） |
| MY-R3-G13 | `SELECT 1; `；`SET @x = 1; ` | §1.2/§11 多语句（分号分隔）：语句结束后应回到语句起始 | 空 clause，返回 200 项表达式函数/关键字噪音（含 `ABS`/`ADDDATE`，缺 `SELECT`/`SET`） |
| MY-R3-G14 | `SELECT * FROM (VALUES ROW(1, 2)) AS t (a, b) WHERE t.` | §3.2 派生表列清单 + §3.5 `VALUES ROW(...)` 表值构造器：列别名应重命名为 `a,b` | 返回 0 项（`(SELECT ...) AS t (a, b)` 已记录 MY-R2-G06） |
| MY-R3-G15 | `SELECT SETVAL(`（`Dialect::MariaDb`） | §12 MariaDB `SETVAL()` 序列函数：应补序列名，至少不应退化为普通 SELECT 表达式/函数候选 | 退化为 `select`，200 项含 `ABS`/`COUNT` |
| MY-R3-G16 | `ALTER SEQUENCE seq1 `；`SHOW CREATE `；`DROP SEQUENCE IF EXISTS `（`Dialect::MariaDb`） | §12 MariaDB 序列配套语句：`ALTER SEQUENCE` 应补 `RESTART`/`INCREMENT`/`MINVALUE`/`MAXVALUE`/`CACHE` 等；`SHOW CREATE ` 关键字列表应含 `SEQUENCE`；`DROP SEQUENCE IF EXISTS ` 应补序列名而非 DROP 对象关键字 | `ALTER SEQUENCE seq1 ` 为空；`SHOW CREATE ` 只给 9 个对象类型且无 `SEQUENCE`；`DROP SEQUENCE IF EXISTS ` 返回 17 个 DROP 关键字（含 `TABLE`/`VIEW`），`Catalog` 也无序列元数据 |

### 7.2 MySQL / MariaDB 第三轮新增回归面（已支持）

以下已由 `mysql_third_audit_supported_features` / `mariadb_third_audit_supported_features` 固化：

| 类别 | 代表输入 / 断言 | 文档依据 |
| --- | --- | --- |
| 查询尾部 | `SELECT * FROM users INTO OUTFILE 'x' `（`CHARACTER SET`/`FIELDS`/`LINES`）、`... CHARACTER SET `（字符集）、`... FIELDS `（`TERMINATED BY`/`ENCLOSED BY`/`ESCAPED BY`）、`... LINES `（`STARTING BY`/`TERMINATED BY`）、`LOCK IN SHARE `（`MODE`）、`TABLE users ORDER BY id `（`ASC`/`DESC`/`LIMIT`） | §3.1、§3.5 |
| 窗口 / JSON_TABLE | `... EXCLUDE `（`CURRENT ROW`/`GROUP`/`TIES`/`NO OTHERS`）；`JSON_TABLE ... ON `（`EMPTY`/`ERROR`） | §3.1、§3.5 |
| 类型转换 / 表达式 | `CAST(id AS `（`SIGNED`/`UNSIGNED`/`CHAR`/`JSON`）、`CONVERT(name USING `（字符集）、`INTERVAL 1 `（时间单位） | §10.2 |
| 优化器提示 | `SELECT /*+ `（33 个提示名）、`JOIN_ORDER(users, `（表名）、`SEMIJOIN(`（`DUPSWEEDOUT`/`FIRSTMATCH`/`LOOSESCAN`/`MATERIALIZATION`）、`SET_VAR(`（系统变量含 `sort_buffer_size`） | §3.4、§6.2 |
| CREATE / ALTER TABLE | `CREATE TEMPORARY TABLE IF NOT EXISTS ... LIKE `、`CREATE DATABASE ... ` 选项尾、`PARTITION BY KEY ALGORITHM =`（`DEFAULT/1/2`）、`AS (expr) `（`VIRTUAL/STORED`）、外键引用表后的 `MATCH`/`ON`、`ALTER COLUMN ... SET DEFAULT (1) ` 尾、`CONVERT TO ... COLLATE ` 尾、`ORDER BY id `、`COALESCE PARTITION 2 ` 尾、`EXCHANGE PARTITION ... WITH TABLE `、`RENAME `（`COLUMN/INDEX/KEY/TO/AS`） | §5.2、§5.3 |
| 事件 / 触发器 | `ON COMPLETION `（`NOT/PRESERVE`）、`DISABLE ON `（`REPLICA`）、简单计划 `EVERY 1 DAY DO `（事件体语句起始）、`SET NEW.`（列名） | §5.7、§5.8 |
| 账号 / 权限 | `IDENTIFIED WITH `（认证插件）、`PASSWORD EXPIRE `（`INTERVAL/NEVER/DEFAULT`）、`REQUIRE SSL ` 尾、`SET ROLE ALL EXCEPT `、`GRANT ... WITH ROLE `、`REVOKE ... `（`CASCADE/RESTRICT`） | §5.9 |
| 事务 / SET / SHOW / 维护 | `START TRANSACTION `、`SET @@session.sql_mode = `、`SET autocommit = `、`SHOW OPEN TABLES FROM/WHERE`、`SHOW INDEX FROM ... FROM ... WHERE`、`SHOW COLLATION WHERE`、`SHOW PROFILE `、`SHOW TRIGGERS FROM`、`SHOW CREATE SCHEMA/PROCEDURE`、`EXPLAIN FORMAT =`、`EXPLAIN FOR CONNECTION 1 `、`ANALYZE TABLE ... `、`CHECKSUM TABLE ... QUICK `、`XA START 'x' `（`JOIN/RESUME`） | §7、§8、§9、§5.10 |
| 存储程序 | `DECLARE c CONDITION FOR `（`SQLSTATE/SQLWARNING/NOT FOUND/SQLEXCEPTION`）、`HANDLER FOR NOT `（`FOUND`）、`SIGNAL ... `（`SET`）、`RESIGNAL `（`SQLSTATE`）、`GET STACKED DIAGNOSTICS @a = `（诊断项）、`IF x THEN ` / `CASE ` / `LOOP ` 体起始 | §5.6、§11 |
| 元数据 / MariaDB | `SELECT * FROM app.`；MariaDB `INSERT ... VALUES (...) ` 含 `RETURNING`、`CREATE PROCEDURE p(IN id INT DEFAULT 0) ` 特性、`FOR i IN 1..10 DO ` 语句起始、`ALTER INDEX ... IGNORED ` 尾 | §1.1、§5.6、§12 |

### 7.3 MSSQL 第三轮新增缺口（`#[ignore]`）

| ID | 输入 SQL（光标末尾） | 文档依据 / 期望 | 当前表现 |
| --- | --- | --- | --- |
| MS-R3-G01 | `INSERT INTO dbo.users (id, name) ` | §4.1 `[ (column_list) ] [OUTPUT] { VALUES \| derived_table \| execute_statement \| DEFAULT VALUES }`：列清单闭合后应接 `VALUES`/`SELECT`/`DEFAULT`/`OUTPUT`/`EXEC` 等 | 分类为 `into`，只给表/库候选 |
| MS-R3-G02 | `DELETE TOP (10) dbo.users `；`DELETE TOP (10) dbo.users WHERE ` | §4.3 `DELETE [TOP] [FROM] object [OUTPUT] [FROM ...] [WHERE]`：省略 `FROM` 时目标表后应接 `WHERE`/`OUTPUT`，`WHERE` 后应补列 | 分类为 `from`，返回表/库候选（带 `FROM` 的 `DELETE TOP (10) FROM dbo.users WHERE ` 正常） |
| MS-R3-G03 | `CREATE STATISTICS st ON dbo.users (id) WHERE ` | §5.8 `CREATE STATISTICS ... [WHERE filter_predicate]`：应进入过滤谓词表达式/列补全 | 落入通用 `create` 200 关键字列表，无 `id`/`email` 等列 |
| MS-R3-G04 | `CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(` | §5.7 触发器内 `UPDATE(col)` 函数：应补触发目标表列名 | 分类为 `update`，返回 7 个表/库候选 |
| MS-R3-G05 | `CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE `；`... FROM deleted WHERE ` | §5.7 `inserted`/`deleted` 伪表：应能推导触发目标表列（`id/name/email`） | 返回函数候选，无目标表列 |
| MS-R3-G06 | `ALTER DATABASE app SET READ_ONLY `；`ALTER DATABASE app SET SINGLE_USER WITH ` | §5.1 `ALTER DATABASE ... SET ...`：前者完成后不应落入创建对象选项；后者 `WITH ` 后应补 `ROLLBACK`/`NO_WAIT` | 两处均分类为 `create-object-options`（`WITH/FROM/AS/START/COLLATE/CHARACTER/AUTHORIZATION/DEFAULT/SCHEMA/TO`），无 `ROLLBACK`/`NO_WAIT` |
| MS-R3-G07 | `CREATE TABLE dbo.users (id INT) ON [PRIMARY] `；`... TEXTIMAGE_ON [PRIMARY] `；`CREATE INDEX ix ON dbo.users (id) ON [PRIMARY] ` | §5.2/§5.4 存储目标（`ON filegroup`、`TEXTIMAGE_ON`）后应接 `TEXTIMAGE_ON`/`FILESTREAM_ON`（索引可接 `FILESTREAM_ON`）或结束 | 仍停留在 `mssql-storage-target`，只给 `DEFAULT`/`PRIMARY` |
| MS-R3-G08 | `SELECT ROW_NUMBER() OVER (ORDER BY id `；`SELECT * FROM dbo.users WINDOW w AS (ORDER BY id ` | §3.1 窗口函数 / 2022+ `WINDOW ... AS (...)`：`ORDER BY` 后应补 `ROWS`/`RANGE` 帧子句 | 分类为 `order by`（200 项列/函数/关键字），含 `ASC/DESC` 但缺 `ROWS`/`RANGE` |
| MS-R3-G09 | `SELECT 1; `；`USE app; `；`SET NOCOUNT ON; `；`CREATE PROCEDURE dbo.p AS BEGIN SELECT 1; ` | §1.2/§8 批处理与存储过程多语句：语句/块结束后应回到语句起始（或 `END`），不应给表达式函数 | 空 clause，返回 200 项表达式函数/关键字噪音（含 `ABS`/`SYSDATETIME`） |
| MS-R3-G10 | `SELECT * FROM (VALUES (1, 'a')) AS t (id, name) ` | §3.3 派生表 `(VALUES ...) AS alias (col,...)`：列清单结束后应回到 FROM 尾（`JOIN`/`WHERE` 等） | 分类为 `from`，返回表/库候选，缺 `JOIN`/`WHERE` |
| MS-R3-G11 | `DROP INDEX dbo.users.ix ` | §5.4.5 `DROP INDEX table_or_view_name.index_name`：索引名完成后语句结束，不应再补 `IF` 或其它索引 | 分类为 `mssql-drop-index-name`，仍给 `IF`、`IX_users_email`、`PK_users` |

### 7.4 MSSQL 第三轮新增回归面（已支持）

以下已由 `mssql_third_audit_supported_features` 固化：

| 类别 | 代表输入 / 断言 | 文档依据 |
| --- | --- | --- |
| 表提示 / 连接 / 派生表 | `WITH (INDEX = IX_users_email) `、`WITH (FORCESEEK(IX_users_email(email))) `、`WITH (FORCESCAN) ` 后接 `WHERE/JOIN`；`WITH (NOLOCK, ROWLOCK) WHERE`；`FULL JOIN ... ON`、旧式逗号连接 `WHERE`、`CROSS APPLY dbo.orders `、`(SELECT ...) x (a) WHERE x.` | §3.3、§6.1 |
| 查询尾部 / CTE / XML | `OFFSET 10 ROWS `（`FETCH`）、`FETCH ... ONLY `（`OPTION`）、`FOR SYSTEM_TIME ALL WHERE`、`TABLESAMPLE (10 PERCENT) WHERE`、多 CTE、CTE + `UPDATE cte SET`、`FOR XML RAW ('row') `（`ROOT/ELEMENTS`） | §3.1–§3.5 |
| DML 尾部 | `UPDATE ... SET name .WRITE ('x', 0, 1) WHERE `、`DELETE ... OUTPUT DELETED.* WHERE `、`TRUNCATE TABLE dbo.users `（`WITH`） | §4.2–§4.5 |
| 数据库 / 表选项 | `CREATE DATABASE db COLLATE `、`WITH CATALOG_COLLATION =`、`ALTER DATABASE ... SET PAGE_VERIFY `、`DATA_COMPRESSION =`、`LOCK_ESCALATION =`、`MEMORY_OPTIMIZED = ON, DURABILITY =`、`ENCRYPTED WITH (ENCRYPTION_TYPE =`、`SWITCH PARTITION 1 TO ` | §5.1、§5.3 |
| 索引 | `INCLUDE (name) ` 尾、`WITH (ONLINE =`、列存储 `ORDER (id DESC, `、`ALTER INDEX ... REORGANIZE WITH (LOB_COMPACTION =`、`DROP INDEX ... WITH (ONLINE =` | §5.4.2–§5.4.5 |
| 视图 / 例程 / 类型 / 统计 / 分区 | `CREATE VIEW ... WITH ENCRYPTION, VIEW_METADATA AS`、`CREATE OR ALTER VIEW ... (a, b) `、`CREATE FUNCTION ... WITH EXECUTE AS`、`CREATE PROCEDURE ... WITH EXECUTE AS`、`CREATE FUNCTION ... AS BEGIN ` 语句起始、`CREATE TYPE ... FROM ` / `FROM INT `、`CREATE STATISTICS ... (id, name) ` 尾、`UPDATE STATISTICS ... (PK_users) WITH `、`CREATE PARTITION FUNCTION ... AS RANGE ` | §5.5–§5.8 |
| 触发器 / 其它 DDL | `CREATE TRIGGER ... FOR INSERT, UPDATE, DELETE `、`ON ALL SERVER FOR LOGON `（`AS/NOT`）、`CREATE SYNONYM ... FOR dbo.`、`DROP COLUMN IF `、`DISABLE TRIGGER `（名称） | §5.3、§5.7、§5.8 |
| 权限 / 事务 / SET / 游标 / EXEC / 管理 | `DENY ... TO`、`REVOKE ... CASCADE`（`AS`）、`COMMIT TRAN ... DELAYED_DURABILITY =`、`SET DATEFORMAT/DEADLOCK_PRIORITY/STATISTICS`、`SET/DECLARE @cur CURSOR ... FOR SELECT ... WHERE`、`FETCH `、`WAITFOR `、`EXEC ... WITH`、`EXEC sp_`、`BULK INSERT ... WITH (` 续项、`BACKUP DATABASE ... WITH (` 续项、`DBCC CHECKDB ... WITH ` | §5.9–§9 |
| 标识符 / 临时对象 / 系统目录 | `sys.`（`objects`/`tables`）、`sys.objects WHERE`、`INFORMATION_SCHEMA.`、`app.dbo.`、`$PARTITION.pf(id)`、`CREATE TABLE #tmp ...; SELECT * FROM #tmp WHERE`、`DECLARE @t TABLE ...; SELECT * FROM @t WHERE` | §1.1、§3.3、§10 |

### 7.5 维护提示

1. 第三轮缺口测试均为 `#[ignore]`；修复后去掉属性并与前面的回归一起跑。`mysql_third_audit_known_gaps` 中 MY-R3-G01 当前首个失败点是 clause 名（`mysql-no-suggest` vs `mysql-from`），修复时以实际子句命名为准调整期望。
2. `ms_syntax` 之外，`CREATE ASSEMBLY a FROM 'x' WITH (` 继续归入 §5.3 的 MS-G15；`INSERT BULK dbo.users (id, ` 是 §5.3 `INSERT BULK dbo.users (` 的补充输入（返回通用 `insert` 关键字列表），未重复建 ID。
3. `MySQL_SYNTAX.md` §12 的 `WITH SYSTEM ` 在第三轮探测中返回 `mysql-cte-as`（只给 `AS`），与 §5.1 所写「提示 `VERSIONING`」不一致，说明该输入已提前落入 CTE `WITH` 分支；修复 `WITH SYSTEM VERSIONING` 时一并覆盖 `WITH SYSTEM `。
4. 第二轮 §6.5 的修复顺序仍然有效；建议第三轮先处理影响日常输入的 MY-R3-G01 / MY-R3-G12 / MY-R3-G13 / MY-R3-G09 与 MS-R3-G01 / MS-R3-G02 / MS-R3-G06 / MS-R3-G09。
