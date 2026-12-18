# SQL 补全测试计划执行结果

- 生成时间：2026-12-18 15:32:53
- 测试计划：`prd/SQL_COMPLETION_TEST_PLAN.md`
- 生成脚本：`scripts/sql_completion_audit.py`
- 执行方式：逐条执行计划 §1/§2 回归用例 + 以 `SQL_AUDIT_LOG` 审计模式运行 MySQL/MSSQL sweep 测试（含 `--ignored` 缺口测试），逐断言记录通过/失败。

## 1. 汇总

| 范围 | 用例/断言数 | 通过 | 失败 / 未实现 |
| --- | ---: | ---: | ---: |
| 计划 §1–§2 回归用例（按 ID 逐条执行，不含已知缺口行） | 304 | 304 | 0 |
| 计划标注为已知缺口的回归行（MS-A15/A16） | 2 | 0 | 2 |
| sweep 非 ignore 测试断言（MySQL+MSSQL） | 1619 | 1619 | 0 |
| sweep 缺口测试断言（MySQL+MSSQL，含已移出 ignore 的用例） | 335 | 335 | 0 |

> `sweep` 返回码：mysql normal=0, ignored=0；mssql normal=0, ignored=0。

## 2. §1–§2 回归用例结果

全部回归用例通过，未发现未实现项。

## 3. 未实现功能（已知缺口测试逐断言结果）

共有 **0** 条缺口断言失败（未实现），335 条缺口断言通过。

- 未实现缺口 ID（0 个）：无
- 已实现并通过的缺口 ID：MY-G01, MY-G02, MY-G03, MY-G04, MY-G05, MY-G06, MY-G07, MY-G08, MY-G09, MY-G10, MS-G01, MS-G02, MS-G03, MS-G04, MS-G05, MS-G06, MS-G07, MS-G08, MS-G09, MS-G10, MS-G11, MS-G12, MS-G13, MS-G14, MS-G15, MS-G16, MS-G17, MS-G18, MY-R2-G01, MY-R2-G01b, MY-R2-G02, MY-R2-G03, MY-R2-G04, MY-R2-G05, MY-R2-G06, MY-R2-G07, MY-R2-G08, MY-R2-G09, MY-R2-G10, MY-R2-G11, MY-R2-G12, MY-R2-G13, MS-R2-G01, MS-R2-G02, MS-R2-G03, MS-R2-G04, MS-R2-G05, MS-R2-G06, MS-R2-G07, MS-R2-G08, MS-R2-G09, MS-R2-G10, MS-R2-G11, MS-R2-G12, MS-R2-G13, MS-R2-G14, MS-R2-G15, MS-R2-G16, MS-R2-G17, MS-R2-G18, MS-R2-G19, MY-R3-G01, MY-R3-G02, MY-R3-G03, MY-R3-G04, MY-R3-G05, MY-R3-G06, MY-R3-G07, MY-R3-G08, MY-R3-G09, MY-R3-G10, MY-R3-G11, MY-R3-G12, MY-R3-G13, MY-R3-G14, MY-R3-G15, MY-R3-G16, MS-R3-G01, MS-R3-G02, MS-R3-G03, MS-R3-G04, MS-R3-G05, MS-R3-G06, MS-R3-G07, MS-R3-G08, MS-R3-G09, MS-R3-G10, MS-R3-G11
- 未匹配到断言的 ID：无

### 3.1 缺口测试函数汇总

| 测试函数 | 断言数 | 失败 | 通过 |
| --- | ---: | ---: | ---: |
| `mariadb_second_audit_known_gaps` | 1 | 0 | 1 |
| `mariadb_syntax_audit_gaps` | 24 | 0 | 24 |
| `mariadb_third_audit_known_gaps` | 4 | 0 | 4 |
| `mssql_audit_known_gaps` | 73 | 0 | 73 |
| `mssql_known_syntax_gaps` | 27 | 0 | 27 |
| `mssql_second_audit_known_gaps` | 53 | 0 | 53 |
| `mssql_third_audit_known_gaps` | 25 | 0 | 25 |
| `mysql_audit_known_gaps` | 34 | 0 | 34 |
| `mysql_known_syntax_gaps` | 12 | 0 | 12 |
| `mysql_second_audit_known_gaps` | 53 | 0 | 53 |
| `mysql_third_audit_known_gaps` | 29 | 0 | 29 |

### 3.2 按计划缺口 ID 汇总（§3 / §6 / §7）

| ID | 输入 SQL | 状态 | 说明 |
| --- | --- | --- | --- |
| MY-G01 | `SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G02 | `INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE name = new.` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G03 | `CREATE DEFINER = CURRENT_USER PROCEDURE p () ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G04 | `CREATE PROCEDURE p() BEGIN IF v THEN SELECT * FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G05 | `CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT * FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G06 | `UPDATE LOW_PRIORITY IGNORE users SET ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G07 | `SELECT COUNT(DISTINCT ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G08 | `SET @x = 1; SELECT * FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G09 | `` SELECT * FROM `app`.`users` WHERE  `` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-G10 | `CREATE PROCEDURE p() BEGIN WHILE x DO END ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G01 | `SELECT * FROM dbo.users FOR XML PATH ('row'), ROOT ('root'), ELEMENTS XSINIL ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G02 | `SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G03 | `SELECT * FROM dbo.users GROUP BY id WITH ROLLUP ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G04 | `SELECT TOP (10) WITH TIES ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G05 | `SELECT CASE WHEN ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G06 | `INSERT TOP (10) INTO dbo.users (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G07 | `INSERT INTO dbo.users (id) OUTPUT INSERTED.id, DELETED.id ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G08 | `UPDATE dbo.users WITH (UPDLOCK) SET ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G09 | `DELETE FROM dbo.users WITH (ROWLOCK) WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G10 | `MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN DELETE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G11 | `MERGE INTO users t USING orders s ON t.id = s.id OUTPUT $action, ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G12 | `ALTER TABLE dbo.users ADD PERIOD FOR ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G13 | `ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) MASKED WITH (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G14 | `DECLARE @a INT = 1, @b ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G15 | `CREATE ASSEMBLY a FROM 'x' WITH (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G16 | `CREATE PARTITION FUNCTION pf (INT) AS RANGE RIGHT FOR VALUES (1, ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G17 | `BEGIN CATCH SELECT * FROM dbo.users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-G18 | `DROP PROCEDURE IF  / DROP TYPE/SYNONYM/SEQUENCE/USER/ROLE/LOGIN IF ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G01 | `SELECT * FROM users WHERE  / SELECT * FROM users GROUP BY  / SELECT * FROM users ORDER BY  / SELECT * FROM users HAVING  / \nWHERE  / SELECT * FROM users # c\nWHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G01b | `WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE  / CREATE TABLE users AS SELECT * FROM users WHERE  / CREATE [DEFINER = 'u'@'h'] VIEW v AS SELECT * FROM users WHERE  / ALTER VIEW v AS SELECT * FROM users WHERE  / DESC SELECT * FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G02 | `INSERT INTO users (id, name) VALUES (1, 'a')  / INSERT INTO users SET id = 1  / Dialect::MySql` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G03 | `UPDATE users SET id = 1 WHERE id = 1 ORDER BY  / UPDATE users SET id = 1 ORDER BY ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G04 | `UPDATE users PARTITION (p0) SET ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G05 | `INSERT INTO users (id) VALUES (1) ON DUPLICATE KEY UPDATE name = VALUES(` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G06 | `SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G07 | `CREATE DEFINER = CURRENT_USER FUNCTION f(a INT) RETURNS INT  / CREATE DEFINER = CURRENT_USER TRIGGER trg AFTER DELETE ON users FOR EACH ROW  / CREATE DEFINER = CURRENT_USER EVENT ev ON SCHEDULE EVERY 1 DAY ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G08 | `CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE  / ... DECLARE v CURSOR INSENSITIVE SCROLL FOR SELECT * FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G09 | `SELECT * FROM users WHERE id NOT IN ( / ... id = ALL ( / ... id = SOME ( / UPDATE users SET id = (SELECT ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G10 | `CREATE INDEX ix ON users (id ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G11 | `ALTER TABLE users CHARACTER SET ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G12 | `GRANT SELECT ON FUNCTION app.` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R2-G13 | `INSERT INTO users (id) SELECT id FROM users  / Dialect::MariaDb` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G01 | `SELECT * FROM dbo.users OPTION (EXPAND  / (FORCE  / (KEEP  / (KEEPFIXED  / (ROBUST ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G02 | `WITH cte AS ( / WITH cte (a, b) AS ( / WITH cte AS (SELECT id FROM dbo.users) ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G03 | `CREATE FUNCTION dbo.f () RETURNS INT WITH RETURNS NULL ON  / ... WITH CALLED ON ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G04 | `CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G05 | `CREATE FUNCTION dbo.f () RETURNS INT AS BEGIN RETURN  / ALTER TABLE dbo.users ADD c AS ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G06 | `UPDATE STATISTICS dbo.users (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G07 | `CREATE XML INDEX xi ON dbo.users (name) USING XML INDEX ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G08 | `ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G09 | `CREATE PARTITION SCHEME ps AS PARTITION  / ... AS PARTITION pf TO  / ... AS PARTITION pf TO (PRIMARY ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G10 | `GRANT SELECT ON TYPE::` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G11 | `DECLARE @a INT =  / DECLARE @a INT,  / DECLARE @a INT = 1, @b INT =  / DECLARE @t ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G12 | `IF 1 = 1 BEGIN  / WHILE 1 = 1 BEGIN  / BEGIN TRY SELECT 1; END TRY  / IF 1 = 1 BEGIN SELECT 1; END ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G13 | `DELETE dbo.users  / INSERT INTO dbo.users (id) VALUES (1)  / INSERT ... VALUES (1), (2)  / INSERT ... DEFAULT VALUES  / INSERT INTO dbo.users (id) EXEC dbo.sp_test ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G14 | `SELECT * FROM dbo.users GROUP BY id ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G15 | `ALTER TABLE dbo.users REBUILD PARTITION = ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G16 | `CREATE TABLE dbo.t (id INT, UNIQUE CLUSTERED (id)  / CREATE TABLE dbo.t (id INT, INDEX ix CLUSTERED (id) ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G17 | `SELECT @@` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G18 | `EXEC dbo.sp_test @a =  / CREATE SCHEMA s AUTHORIZATION  / CREATE USER u1 FOR LOGIN  / DROP USER/ROLE/LOGIN/TYPE IF EXISTS ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R2-G19 | `SELECT * FROM dbo.users FOR XML RAW ( / ... PATH ('row') ROOT ( / ... PATH ('row') ELEMENTS  / ALTER TABLE dbo.users DROP COLUMN name ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G01 | `SELECT id INTO @a  / SELECT id INTO @a FROM users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G02 | `CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G03 | `CREATE SPATIAL REFERENCE SYSTEM 9999  / DROP SPATIAL REFERENCE SYSTEM ...` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G04 | `ALTER TABLE users DROP name ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G05 | `ALTER TABLE users COMMENT = 'x' ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G06 | `ALTER TABLE users ALTER COLUMN name SET DEFAULT 'x' ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G07 | `ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G08 | `ALTER TABLE users ADD (age INT, b INT) ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G09 | `LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G10 | `CREATE TABLE users (id INT) PARTITION BY RANGE (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 VALUES LESS THAN (10) (SUBPARTITION s0 ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G11 | `CREATE PROCEDURE p() BEGIN INSERT INTO users (` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G12 | `CREATE PROCEDURE p() BEGIN SELECT 1;  / CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G13 | `SELECT 1;  / SET @x = 1; ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G14 | `SELECT * FROM (VALUES ROW(1, 2)) AS t (a, b) WHERE t.` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G15 | `SELECT SETVAL( / Dialect::MariaDb` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MY-R3-G16 | `ALTER SEQUENCE seq1  / SHOW CREATE  / DROP SEQUENCE IF EXISTS  / Dialect::MariaDb` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G01 | `INSERT INTO dbo.users (id, name) ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G02 | `DELETE TOP (10) dbo.users  / DELETE TOP (10) dbo.users WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G03 | `CREATE STATISTICS st ON dbo.users (id) WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G04 | `CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G05 | `CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE  / ... FROM deleted WHERE ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G06 | `ALTER DATABASE app SET READ_ONLY  / ALTER DATABASE app SET SINGLE_USER WITH ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G07 | `CREATE TABLE dbo.users (id INT) ON [PRIMARY]  / ... TEXTIMAGE_ON [PRIMARY]  / CREATE INDEX ix ON dbo.users (id) ON [PRIMARY] ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G08 | `SELECT ROW_NUMBER() OVER (ORDER BY id  / SELECT * FROM dbo.users WINDOW w AS (ORDER BY id ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G09 | `SELECT 1;  / USE app;  / SET NOCOUNT ON;  / CREATE PROCEDURE dbo.p AS BEGIN SELECT 1; ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G10 | `SELECT * FROM (VALUES (1, 'a')) AS t (id, name) ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |
| MS-R3-G11 | `DROP INDEX dbo.users.ix ` | 已实现 | 缺口测试断言已通过（已移出 `#[ignore]`） |

- 缺口 ID 中已有断言通过：MY-G01, MY-G02, MY-G03, MY-G04, MY-G05, MY-G06, MY-G07, MY-G08, MY-G09, MY-G10, MS-G01, MS-G02, MS-G03, MS-G04, MS-G05, MS-G06, MS-G07, MS-G08, MS-G09, MS-G10, MS-G11, MS-G12, MS-G13, MS-G14, MS-G15, MS-G16, MS-G17, MS-G18, MY-R2-G01, MY-R2-G01b, MY-R2-G02, MY-R2-G03, MY-R2-G04, MY-R2-G05, MY-R2-G06, MY-R2-G07, MY-R2-G08, MY-R2-G09, MY-R2-G10, MY-R2-G11, MY-R2-G12, MY-R2-G13, MS-R2-G01, MS-R2-G02, MS-R2-G03, MS-R2-G04, MS-R2-G05, MS-R2-G06, MS-R2-G07, MS-R2-G08, MS-R2-G09, MS-R2-G10, MS-R2-G11, MS-R2-G12, MS-R2-G13, MS-R2-G14, MS-R2-G15, MS-R2-G16, MS-R2-G17, MS-R2-G18, MS-R2-G19, MY-R3-G01, MY-R3-G02, MY-R3-G03, MY-R3-G04, MY-R3-G05, MY-R3-G06, MY-R3-G07, MY-R3-G08, MY-R3-G09, MY-R3-G10, MY-R3-G11, MY-R3-G12, MY-R3-G13, MY-R3-G14, MY-R3-G15, MY-R3-G16, MS-R3-G01, MS-R3-G02, MS-R3-G03, MS-R3-G04, MS-R3-G05, MS-R3-G06, MS-R3-G07, MS-R3-G08, MS-R3-G09, MS-R3-G10, MS-R3-G11

### 3.3 全部未实现断言明细（按测试函数）

### 3.4 缺口测试中通过的断言（需复核）

| 测试函数 | 类型 | 输入 SQL | 期望 |
| --- | --- | --- | --- |
| `mariadb_third_audit_known_gaps` | absent | `SELECT SETVAL(` | `ABS | COUNT` |
| `mariadb_second_audit_known_gaps` | has | `INSERT INTO users (id) SELECT id FROM users ` | `RETURNING` |
| `mariadb_syntax_audit_gaps` | has | `CREATE OR REPLACE ` | `TABLE | PROCEDURE | FUNCTION | TRIGGER | VIEW` |
| `mysql_audit_known_gaps` | has | `CREATE TABLE users (id INT) ` | `KEY_BLOCK_SIZE | COMPRESSION | DATA DIRECTORY | INDEX DIRECTORY | ENCRYPTION | STATS_AUTO_RECALC | STATS_PERSISTENT | STATS_SAMPLE_PAGES | AVG_ROW_LENGTH | MAX_ROWS | MIN_ROWS | PACK_KEYS | DELAY_KEY_WRITE | CHECKSUM | INSERT_METHOD | UNION | TABLESPACE | ENGINE_ATTRIBUTE | SECONDARY_ENGINE_ATTRIBUTE` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users WHERE ` | `where` |
| `mysql_known_syntax_gaps` | has | `SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ` | `USE | IGNORE | FORCE` |
| `mariadb_third_audit_known_gaps` | has | `ALTER SEQUENCE seq1 ` | `RESTART | INCREMENT | MINVALUE | MAXVALUE | CACHE` |
| `mysql_third_audit_known_gaps` | clause | `SELECT id INTO @a ` | `mysql-from` |
| `mariadb_syntax_audit_gaps` | has | `REPLACE INTO users (id) VALUES (1) ` | `RETURNING` |
| `mysql_audit_known_gaps` | has | `CREATE TABLE users (id INT) COMPRESSION = ` | `'ZLIB' | 'LZ4' | 'NONE'` |
| `mysql_known_syntax_gaps` | absent | `SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ` | `orders` |
| `mariadb_third_audit_known_gaps` | has | `SHOW CREATE ` | `SEQUENCE` |
| `mariadb_third_audit_known_gaps` | absent | `DROP SEQUENCE IF EXISTS ` | `TABLE | VIEW` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_third_audit_known_gaps` | has | `SELECT id INTO @a ` | `FROM` |
| `mariadb_syntax_audit_gaps` | has | `REPLACE INTO users SET id = 1 ` | `RETURNING` |
| `mysql_audit_known_gaps` | has | `CREATE TABLE users (id INT) DELAY_KEY_WRITE = ` | `0 | 1` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users WHERE ` | `where` |
| `mysql_third_audit_known_gaps` | clause | `SELECT id INTO @a FROM users WHERE ` | `where` |
| `mariadb_syntax_audit_gaps` | has | `DELETE FROM users WHERE id = 1 ` | `RETURNING` |
| `mysql_audit_known_gaps` | has | `CREATE TABLE users (id INT) STATS_SAMPLE_PAGES = ` | `DEFAULT | 0 | 1` |
| `mysql_known_syntax_gaps` | has | `INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE name = new.` | `id | name | email` |
| `mariadb_syntax_audit_gaps` | has | `CREATE SEQUENCE seq1 ` | `AS | START | INCREMENT | MINVALUE | MAXVALUE | CYCLE | CACHE` |
| `mysql_audit_known_gaps` | has | `CREATE TABLE users (id INT) PARTITION BY HASH (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 ` | `VALUES | ENGINE | COMMENT` |
| `mysql_known_syntax_gaps` | has | `CREATE DEFINER = CURRENT_USER PROCEDURE p () ` | `COMMENT | LANGUAGE | DETERMINISTIC | BEGIN | SELECT` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_third_audit_known_gaps` | has | `SELECT id INTO @a FROM users WHERE ` | `id | email` |
| `mariadb_syntax_audit_gaps` | has | `CREATE OR REPLACE SEQUENCE seq1 ` | `AS | START | INCREMENT | MINVALUE | MAXVALUE | CYCLE | CACHE` |
| `mysql_audit_known_gaps` | has | `GRANT SELECT (id, ` | `name | email` |
| `mysql_known_syntax_gaps` | clause | `CREATE PROCEDURE p() BEGIN IF v THEN SELECT * FROM users WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users GROUP BY ` | `group by` |
| `mysql_third_audit_known_gaps` | clause | `CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ` | `mysql-event-do-start` |
| `mariadb_syntax_audit_gaps` | has | `CREATE SEQUENCE seq1 AS ` | `INT | BIGINT` |
| `mysql_audit_known_gaps` | has | `IMPORT TABLE users ` | `FROM` |
| `mysql_third_audit_known_gaps` | has | `CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ` | `SELECT | BEGIN` |
| `mariadb_syntax_audit_gaps` | has | `CREATE SEQUENCE seq1 NO ` | `MINVALUE | MAXVALUE | CYCLE | CACHE` |
| `mysql_audit_known_gaps` | has | `CLONE ` | `LOCAL | INSTANCE` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users GROUP BY ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_known_syntax_gaps` | has | `CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT * FROM users WHERE ` | `id | name | email` |
| `mysql_third_audit_known_gaps` | has | `CREATE SPATIAL REFERENCE SYSTEM 9999 ` | `NAME | DEFINITION` |
| `mariadb_syntax_audit_gaps` | has | `CREATE SEQUENCE seq1 START WITH 1 ` | `INCREMENT | MINVALUE | MAXVALUE | CYCLE | CACHE` |
| `mysql_audit_known_gaps` | has | `SHOW BINLOG EVENTS ` | `IN | FROM | LIMIT` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users GROUP BY ` | `group by` |
| `mysql_known_syntax_gaps` | has | `UPDATE LOW_PRIORITY IGNORE users SET ` | `id | name | email` |
| `mysql_third_audit_known_gaps` | has | `ALTER TABLE users DROP name ` | `ADD | DROP` |
| `mariadb_syntax_audit_gaps` | has | `CREATE SEQUENCE seq1 INCREMENT BY 1 ` | `START | MINVALUE | MAXVALUE | CYCLE | CACHE` |
| `mysql_audit_known_gaps` | has | `SHOW RELAYLOG EVENTS ` | `IN | FROM | LIMIT` |
| `mysql_known_syntax_gaps` | has | `SELECT COUNT(DISTINCT ` | `id | name | email` |
| `mysql_third_audit_known_gaps` | absent | `ALTER TABLE users DROP name ` | `id | email` |
| `mariadb_syntax_audit_gaps` | absent | `SELECT NEXT VALUE FOR ` | `ABS | COUNT` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users GROUP BY ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_audit_known_gaps` | has | `SELECT * FROM users WHERE id IN (` | `SELECT` |
| `mysql_known_syntax_gaps` | clause | `SET @x = 1; SELECT * FROM users WHERE ` | `where` |
| `mysql_third_audit_known_gaps` | has | `ALTER TABLE users COMMENT = 'x' ` | `ADD | DROP` |
| `mariadb_syntax_audit_gaps` | absent | `SELECT PREVIOUS VALUE FOR ` | `ABS | COUNT` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users ORDER BY ` | `order by` |
| `mysql_audit_known_gaps` | has | `SELECT * FROM users WHERE id = ANY (` | `SELECT` |
| `mysql_known_syntax_gaps` | clause | `` SELECT * FROM `app`.`users` WHERE  `` | `where` |
| `mysql_third_audit_known_gaps` | absent | `ALTER TABLE users ALTER COLUMN name SET DEFAULT 'x' ` | `addtime | ABS` |
| `mariadb_syntax_audit_gaps` | has | `CREATE PROCEDURE p(IN id INT ` | `DEFAULT` |
| `mysql_audit_known_gaps` | has | `SELECT (SELECT ` | `SELECT` |
| `mysql_known_syntax_gaps` | has | `CREATE PROCEDURE p() BEGIN WHILE x DO END ` | `WHILE` |
| `mysql_third_audit_known_gaps` | has | `ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ` | `COLLATE | ADD` |
| `mysql_audit_known_gaps` | has | `SELECT * FROM users GROUP BY id WITH ROLLUP ` | `HAVING` |
| `mysql_known_syntax_gaps` | absent | `CREATE PROCEDURE p() BEGIN WHILE x DO END ` | `DO` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users ORDER BY ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mariadb_syntax_audit_gaps` | has | `CREATE PROCEDURE p(IN id INT DEFAULT ` | `NOW | CONCAT` |
| `mysql_third_audit_known_gaps` | has | `ALTER TABLE users ADD (age INT, b INT) ` | `ADD | DROP` |
| `mysql_audit_known_gaps` | has | `SELECT * FROM users WINDOW w AS (ORDER BY id ` | `ASC | DESC | ROWS | RANGE` |
| `mysql_audit_known_gaps` | has | `SELECT ROW_NUMBER() OVER (ORDER BY id ` | `ASC | DESC | ROWS | RANGE` |
| `mariadb_syntax_audit_gaps` | has | `CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO SELECT 1; END ` | `FOR` |
| `mysql_third_audit_known_gaps` | absent | `LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ` | `REPLACE | IGNORE | INTO | LINES` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users ORDER BY ` | `order by` |
| `mariadb_syntax_audit_gaps` | has | `CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO SELECT 1; END FOR ` | `SELECT | SET | FOR` |
| `mysql_third_audit_known_gaps` | has | `LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ` | `SET` |
| `mariadb_syntax_audit_gaps` | has | `BEGIN NOT ATOMIC ` | `SELECT | SET | BEGIN` |
| `mysql_audit_known_gaps` | has | `UPDATE LOW_PRIORITY users SET ` | `id | name | email` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users ORDER BY ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mariadb_syntax_audit_gaps` | absent | `BEGIN NOT ATOMIC SELECT 1; END ` | `IF | CASE | LOOP | REPEAT | WHILE` |
| `mysql_third_audit_known_gaps` | has | `CREATE TABLE users (id INT) PARTITION BY RANGE (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 VALUES LESS THAN (10) (SUBPARTITION s0 ` | `ENGINE | COMMENT | TABLESPACE` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users HAVING ` | `having` |
| `mariadb_syntax_audit_gaps` | has | `CREATE TABLE users (id INT) WITH SYSTEM ` | `VERSIONING` |
| `mysql_audit_known_gaps` | has | `UPDATE IGNORE users SET ` | `id | name | email` |
| `mysql_third_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN INSERT INTO users (` | `id | name | email` |
| `mariadb_syntax_audit_gaps` | absent | `CREATE TABLE users (id INT) WITH SYSTEM VERSIONING ` | `AS` |
| `mysql_audit_known_gaps` | has | `LOAD XML INFILE 'x' INTO TABLE users ROWS IDENTIFIED BY '<x>' ` | `( | SET` |
| `mysql_third_audit_known_gaps` | absent | `CREATE PROCEDURE p() BEGIN INSERT INTO users (` | `orders | v_users` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users HAVING ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mariadb_syntax_audit_gaps` | has | `ALTER TABLE users ALTER INDEX idx_users_email ` | `VISIBLE | INVISIBLE | IGNORED` |
| `mysql_third_audit_known_gaps` | clause | `CREATE PROCEDURE p() BEGIN SELECT 1; ` | `mysql-program-statement` |
| `mysql_audit_known_gaps` | absent | `LOAD XML INFILE 'x' INTO TABLE users ROWS IDENTIFIED BY '<x>' ` | `REPLACE | IGNORE | INTO | FIELDS` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users HAVING ` | `having` |
| `mariadb_syntax_audit_gaps` | has | `ALTER TABLE users ALTER INDEX idx_users_email NOT ` | `IGNORED` |
| `mysql_third_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN SELECT 1; ` | `SELECT | SET | DECLARE` |
| `mysql_audit_known_gaps` | absent | `ALTER TABLE users DISCARD TABLESPACE ` | `ADD | DROP | MODIFY` |
| `mysql_third_audit_known_gaps` | absent | `CREATE PROCEDURE p() BEGIN SELECT 1; ` | `ABS | ADDDATE` |
| `mysql_audit_known_gaps` | absent | `ALTER TABLE users IMPORT TABLESPACE ` | `ADD | DROP | MODIFY` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users HAVING ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_audit_known_gaps` | absent | `ALTER TABLE users SECONDARY_LOAD ` | `ADD | DROP | MODIFY` |
| `mysql_second_audit_known_gaps` | clause | `SELECT * FROM users # c WHERE ` | `where` |
| `mysql_third_audit_known_gaps` | clause | `CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ` | `mysql-program-statement` |
| `mysql_third_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ` | `SELECT | SET | DECLARE` |
| `mysql_audit_known_gaps` | absent | `ALTER TABLE users SECONDARY_UNLOAD ` | `ADD | DROP | MODIFY` |
| `mariadb_syntax_audit_gaps` | has | `ANALYZE FORMAT = JSON SELECT * FROM users WHERE ` | `id | email` |
| `mysql_third_audit_known_gaps` | absent | `CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ` | `ABS | ADDDATE` |
| `mysql_audit_known_gaps` | has | `SHOW FULL COLUMNS FROM users ` | `FROM | IN | LIKE | WHERE` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM users # c WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mariadb_syntax_audit_gaps` | has | `ANALYZE FORMAT=JSON ` | `SELECT` |
| `mysql_third_audit_known_gaps` | absent | `SELECT 1; ` | `ABS | ADDDATE` |
| `mysql_audit_known_gaps` | has | `STOP REPLICA ` | `IO_THREAD | SQL_THREAD` |
| `mysql_second_audit_known_gaps` | clause | `WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE ` | `where` |
| `mysql_third_audit_known_gaps` | has | `SELECT 1; ` | `SELECT | SET` |
| `mysql_audit_known_gaps` | has | `CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ENABLE ` | `COMMENT | DO` |
| `mysql_third_audit_known_gaps` | absent | `SET @x = 1; ` | `ABS | ADDDATE` |
| `mysql_audit_known_gaps` | has | `CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DISABLE ` | `COMMENT | DO` |
| `mysql_third_audit_known_gaps` | has | `SET @x = 1; ` | `SELECT | SET` |
| `mysql_second_audit_known_gaps` | absent | `WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_audit_known_gaps` | has | `ALTER EVENT ev ENABLE ` | `COMMENT | DO` |
| `mysql_second_audit_known_gaps` | clause | `CREATE TABLE users AS SELECT * FROM users WHERE ` | `where` |
| `mysql_third_audit_known_gaps` | has | `SELECT * FROM (VALUES ROW(1, 2)) AS t (a, b) WHERE t.` | `a | b` |
| `mysql_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN LOOP SELECT 1; END LOOP ` | `SELECT | SET` |
| `mysql_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN WHILE x DO SELECT 1; END WHILE ` | `SELECT | SET` |
| `mysql_second_audit_known_gaps` | absent | `CREATE TABLE users AS SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_audit_known_gaps` | has | `CREATE PROCEDURE p() BEGIN REPEAT SELECT 1; UNTIL x END REPEAT ` | `SELECT | SET` |
| `mysql_second_audit_known_gaps` | clause | `CREATE VIEW v AS SELECT * FROM users WHERE ` | `where` |
| `mysql_audit_known_gaps` | clause | `SELECT * FROM (users JOIN orders ON users.id = orders.user_id) WHERE ` | `where` |
| `mysql_audit_known_gaps` | clause | `SELECT * FROM { OJ users LEFT OUTER JOIN orders ON users.id = orders.user_id } WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | absent | `CREATE VIEW v AS SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_second_audit_known_gaps` | clause | `CREATE DEFINER = 'u'@'h' VIEW v AS SELECT * FROM users WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | absent | `CREATE DEFINER = 'u'@'h' VIEW v AS SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_second_audit_known_gaps` | clause | `ALTER VIEW v AS SELECT * FROM users WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | absent | `ALTER VIEW v AS SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_second_audit_known_gaps` | clause | `DESC SELECT * FROM users WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | absent | `DESC SELECT * FROM users WHERE ` | `DISTINCT | INTO | HIGH_PRIORITY` |
| `mysql_second_audit_known_gaps` | absent | `INSERT INTO users (id, name) VALUES (1, 'a') ` | `RETURNING` |
| `mysql_second_audit_known_gaps` | absent | `INSERT INTO users SET id = 1 ` | `RETURNING` |
| `mysql_second_audit_known_gaps` | has | `UPDATE users SET id = 1 WHERE id = 1 ORDER BY ` | `id | name | email` |
| `mysql_second_audit_known_gaps` | has | `UPDATE users SET id = 1 ORDER BY ` | `id | name | email` |
| `mysql_second_audit_known_gaps` | absent | `UPDATE users SET id = 1 ORDER BY ` | `ASC | DESC` |
| `mysql_second_audit_known_gaps` | absent | `UPDATE users PARTITION (p0) SET ` | `PARTITION` |
| `mysql_second_audit_known_gaps` | has | `INSERT INTO users (id) VALUES (1) ON DUPLICATE KEY UPDATE name = VALUES(` | `id | name | email` |
| `mysql_second_audit_known_gaps` | has | `SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.` | `a | b` |
| `mysql_second_audit_known_gaps` | absent | `SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.` | `id | name` |
| `mysql_second_audit_known_gaps` | has | `CREATE DEFINER = CURRENT_USER FUNCTION f(a INT) RETURNS INT ` | `RETURN | BEGIN | DETERMINISTIC` |
| `mysql_second_audit_known_gaps` | has | `CREATE DEFINER = CURRENT_USER TRIGGER trg AFTER DELETE ON users FOR EACH ROW ` | `SELECT | BEGIN` |
| `mysql_second_audit_known_gaps` | has | `CREATE DEFINER = CURRENT_USER EVENT ev ON SCHEDULE EVERY 1 DAY ` | `ON COMPLETION | DO | ENABLE` |
| `mysql_second_audit_known_gaps` | clause | `CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE ` | `where` |
| `mysql_second_audit_known_gaps` | has | `CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE ` | `id | name | email` |
| `mysql_second_audit_known_gaps` | has | `CREATE PROCEDURE p () BEGIN DECLARE v CURSOR INSENSITIVE SCROLL FOR SELECT * FROM users WHERE ` | `id | name | email` |
| `mysql_second_audit_known_gaps` | has | `SELECT * FROM users WHERE id NOT IN (` | `SELECT` |
| `mysql_second_audit_known_gaps` | has | `SELECT * FROM users WHERE id = ALL (` | `SELECT` |
| `mysql_second_audit_known_gaps` | has | `SELECT * FROM users WHERE id = SOME (` | `SELECT` |
| `mysql_second_audit_known_gaps` | has | `UPDATE users SET id = (SELECT ` | `SELECT` |
| `mysql_second_audit_known_gaps` | has | `CREATE INDEX ix ON users (id ` | `ASC | DESC` |
| `mysql_second_audit_known_gaps` | has | `ALTER TABLE users CHARACTER SET ` | `utf8mb4 | latin1` |
| `mysql_second_audit_known_gaps` | has | `GRANT SELECT ON FUNCTION app.` | `fn_total` |
| `mysql_second_audit_known_gaps` | absent | `GRANT SELECT ON FUNCTION app.` | `orders | users | v_users` |
| `mssql_known_syntax_gaps` | absent | `SELECT * FROM dbo.users FOR XML PATH ('row'), ROOT ('root'), ELEMENTS XSINIL ` | `dbo.orders` |
| `mssql_third_audit_known_gaps` | has | `INSERT INTO dbo.users (id, name) ` | `VALUES | SELECT | DEFAULT | OUTPUT | EXEC` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users WINDOW w AS (` | `PARTITION BY | ORDER BY` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users OPTION (EXPAND ` | `VIEWS` |
| `mssql_known_syntax_gaps` | absent | `SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER ` | `dbo.orders` |
| `mssql_third_audit_known_gaps` | absent | `INSERT INTO dbo.users (id, name) ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users OPTION (FORCE ` | `ORDER` |
| `mssql_known_syntax_gaps` | has | `SELECT * FROM dbo.users GROUP BY id WITH ROLLUP ` | `HAVING | ORDER BY` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users OPTION (KEEP ` | `PLAN` |
| `mssql_third_audit_known_gaps` | has | `DELETE TOP (10) dbo.users ` | `WHERE | OUTPUT` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users OPTION (KEEPFIXED ` | `PLAN` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users WINDOW w AS (PARTITION BY ` | `id | email | name` |
| `mssql_known_syntax_gaps` | has | `SELECT TOP (10) WITH TIES ` | `email | id | name` |
| `mssql_third_audit_known_gaps` | absent | `DELETE TOP (10) dbo.users ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users OPTION (ROBUST ` | `PLAN` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users UNPIVOT (val FOR col IN (` | `id | name | email` |
| `mssql_second_audit_known_gaps` | clause | `WITH cte AS (` | `mssql-select-start` |
| `mssql_known_syntax_gaps` | has | `SELECT CASE WHEN ` | `email | id | name` |
| `mssql_third_audit_known_gaps` | has | `DELETE TOP (10) dbo.users WHERE ` | `id | email | name` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR SYSTEM_TIME AS OF '2020-01-01' ` | `WHERE | JOIN | ORDER BY` |
| `mssql_second_audit_known_gaps` | clause | `WITH cte (a, b) AS (` | `mssql-select-start` |
| `mssql_second_audit_known_gaps` | has | `WITH cte AS (SELECT id FROM dbo.users) ` | `SELECT | INSERT | UPDATE | DELETE` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR SYSTEM_TIME BETWEEN '2020-01-01' AND '2021-01-01' ` | `WHERE | JOIN` |
| `mssql_second_audit_known_gaps` | absent | `WITH cte AS (SELECT id FROM dbo.users) ` | `dbo.orders | dbo.v_users` |
| `mssql_third_audit_known_gaps` | absent | `DELETE TOP (10) dbo.users WHERE ` | `dbo.orders` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM OPENJSON(@json) AS j WHERE j.` | `key | value | type` |
| `mssql_second_audit_known_gaps` | has | `CREATE FUNCTION dbo.f () RETURNS INT WITH RETURNS NULL ON ` | `NULL` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users TABLESAMPLE (10 PERCENT) ` | `WHERE | JOIN` |
| `mssql_third_audit_known_gaps` | has | `CREATE STATISTICS st ON dbo.users (id) WHERE ` | `id | email | name` |
| `mssql_known_syntax_gaps` | has | `INSERT TOP (10) INTO dbo.users (` | `id | name | email` |
| `mssql_audit_known_gaps` | has | `SELECT * INTO #tmp ` | `FROM` |
| `mssql_second_audit_known_gaps` | has | `CREATE FUNCTION dbo.f () RETURNS INT WITH CALLED ON ` | `NULL` |
| `mssql_known_syntax_gaps` | has | `INSERT INTO dbo.users (id) OUTPUT INSERTED.id, DELETED.id ` | `VALUES | SELECT` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT NOT FOR ` | `REPLICATION` |
| `mssql_second_audit_known_gaps` | has | `CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (` | `SELECT` |
| `mssql_third_audit_known_gaps` | absent | `CREATE STATISTICS st ON dbo.users (id) WHERE ` | `ALTER | DATABASE` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, PRIMARY KEY (id) ` | `WITH | ON` |
| `mssql_second_audit_known_gaps` | absent | `CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (` | `dbo.orders` |
| `mssql_known_syntax_gaps` | has | `UPDATE dbo.users WITH (UPDLOCK) SET ` | `email | id | name` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, INDEX ix (id) ` | `WITH | ON` |
| `mssql_third_audit_known_gaps` | has | `CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(` | `id | name | email` |
| `mssql_second_audit_known_gaps` | has | `CREATE FUNCTION dbo.f () RETURNS INT AS BEGIN RETURN ` | `ABS | GETDATE` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users ADD PERIOD FOR ` | `SYSTEM_TIME` |
| `mssql_known_syntax_gaps` | has | `DELETE FROM dbo.users WITH (ROWLOCK) WHERE ` | `email | id | name` |
| `mssql_third_audit_known_gaps` | absent | `CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(` | `dbo.orders | dbo.users` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users DROP COLUMN name WITH (ONLINE = ` | `ON | OFF` |
| `mssql_known_syntax_gaps` | has | `MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN DELETE ` | `WHEN | OUTPUT` |
| `mssql_second_audit_known_gaps` | has | `ALTER TABLE dbo.users ADD c AS ` | `id | ABS | GETDATE` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users SWITCH PARTITION 1 TO dbo.orders PARTITION 1 ` | `WITH` |
| `mssql_known_syntax_gaps` | has | `MERGE INTO users t USING orders s ON t.id = s.id OUTPUT $action, ` | `INSERTED.* | DELETED.*` |
| `mssql_audit_known_gaps` | has | `INSERT INTO dbo.users WITH (TABLOCK) ` | `( | VALUES | SELECT` |
| `mssql_third_audit_known_gaps` | has | `CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE ` | `id | name | email` |
| `mssql_known_syntax_gaps` | has | `ALTER TABLE dbo.users ADD PERIOD FOR ` | `SYSTEM_TIME` |
| `mssql_known_syntax_gaps` | has | `ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) MASKED WITH (` | `FUNCTION` |
| `mssql_known_syntax_gaps` | has | `DECLARE @a INT = 1, @b ` | `INT | NVARCHAR` |
| `mssql_second_audit_known_gaps` | has | `UPDATE STATISTICS dbo.users (` | `PK_users | IX_users_email | ALL` |
| `mssql_third_audit_known_gaps` | has | `CREATE TRIGGER trg ON dbo.users AFTER DELETE AS SELECT * FROM deleted WHERE ` | `id | name | email` |
| `mssql_audit_known_gaps` | has | `INSERT INTO dbo.users WITH (TABLOCK) (` | `id | name | email` |
| `mssql_known_syntax_gaps` | has | `CREATE ASSEMBLY a FROM 'x' WITH (` | `PERMISSION_SET` |
| `mssql_third_audit_known_gaps` | absent | `ALTER DATABASE app SET READ_ONLY ` | `COLLATE | AUTHORIZATION | FROM` |
| `mssql_known_syntax_gaps` | absent | `CREATE ASSEMBLY a FROM 'x' WITH (` | `NOLOCK` |
| `mssql_third_audit_known_gaps` | has | `ALTER DATABASE app SET SINGLE_USER WITH ` | `ROLLBACK | NO_WAIT` |
| `mssql_audit_known_gaps` | has | `INSERT BULK dbo.users (` | `id | name | email` |
| `mssql_known_syntax_gaps` | absent | `CREATE PARTITION FUNCTION pf (INT) AS RANGE RIGHT FOR VALUES (1, ` | `SELECT | INSERT | UPDATE | DELETE` |
| `mssql_third_audit_known_gaps` | has | `CREATE TABLE dbo.users (id INT) ON [PRIMARY] ` | `TEXTIMAGE_ON | FILESTREAM_ON` |
| `mssql_audit_known_gaps` | has | `MERGE INTO users t USING orders s ON t.id = s.id ` | `WHEN | OUTPUT | OPTION` |
| `mssql_third_audit_known_gaps` | has | `CREATE TABLE dbo.users (id INT) TEXTIMAGE_ON [PRIMARY] ` | `FILESTREAM_ON` |
| `mssql_audit_known_gaps` | has | `MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN UPDATE SET name = 'x' ` | `WHEN | OUTPUT | OPTION` |
| `mssql_second_audit_known_gaps` | has | `CREATE XML INDEX xi ON dbo.users (name) USING XML INDEX ` | `PK_users | IX_users_email` |
| `mssql_third_audit_known_gaps` | has | `CREATE INDEX ix ON dbo.users (id) ON [PRIMARY] ` | `FILESTREAM_ON` |
| `mssql_known_syntax_gaps` | has | `BEGIN CATCH SELECT * FROM dbo.users WHERE ` | `email | id | name` |
| `mssql_audit_known_gaps` | empty | `EXEC (N'SELECT 1') ` | `empty` |
| `mssql_second_audit_known_gaps` | has | `ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ` | `ALL` |
| `mssql_known_syntax_gaps` | clause | `BEGIN CATCH SELECT * FROM dbo.users WHERE ` | `where` |
| `mssql_third_audit_known_gaps` | has | `SELECT ROW_NUMBER() OVER (ORDER BY id ` | `ROWS | RANGE` |
| `mssql_audit_known_gaps` | has | `EXEC dbo.sp_test WITH RESULT SETS (` | `(` |
| `mssql_second_audit_known_gaps` | has | `CREATE PARTITION SCHEME ps AS PARTITION ` | `pf` |
| `mssql_known_syntax_gaps` | has | `DROP PROCEDURE IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | has | `SELECT * FROM dbo.users WINDOW w AS (ORDER BY id ` | `ROWS | RANGE` |
| `mssql_audit_known_gaps` | has | `GRANT SELECT ON SCHEMA::dbo TO role1 WITH GRANT OPTION ` | `AS` |
| `mssql_second_audit_known_gaps` | has | `CREATE PARTITION SCHEME ps AS PARTITION pf TO ` | `(` |
| `mssql_known_syntax_gaps` | has | `DROP TYPE IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | absent | `SELECT 1; ` | `ABS | SYSDATETIME` |
| `mssql_second_audit_known_gaps` | has | `CREATE PARTITION SCHEME ps AS PARTITION pf TO (PRIMARY ` | `DEFAULT | PRIMARY` |
| `mssql_known_syntax_gaps` | has | `DROP SYNONYM IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | absent | `USE app; ` | `ABS | SYSDATETIME` |
| `mssql_audit_known_gaps` | has | `DECLARE @a INT = 1, @b INT = ` | `GETDATE | ABS` |
| `mssql_second_audit_known_gaps` | not_empty | `GRANT SELECT ON TYPE::` | `not empty` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l1 FROM WINDOWS WITH ` | `DEFAULT_DATABASE | DEFAULT_LANGUAGE` |
| `mssql_known_syntax_gaps` | has | `DROP SEQUENCE IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | absent | `SET NOCOUNT ON; ` | `ABS | SYSDATETIME` |
| `mssql_audit_known_gaps` | absent | `CREATE OR ALTER ` | `TABLE | INDEX | DATABASE | USER | ROLE | LOGIN | SEQUENCE` |
| `mssql_known_syntax_gaps` | has | `DROP SCHEMA IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | absent | `CREATE PROCEDURE dbo.p AS BEGIN SELECT 1; ` | `ABS | SYSDATETIME` |
| `mssql_second_audit_known_gaps` | has | `DECLARE @a INT = ` | `ABS | GETDATE` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) ` | `WHERE | JOIN | ORDER BY` |
| `mssql_known_syntax_gaps` | has | `DROP USER IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | has | `SELECT * FROM (VALUES (1, 'a')) AS t (id, name) ` | `WHERE | JOIN` |
| `mssql_second_audit_known_gaps` | has | `DECLARE @a INT, ` | `@b` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) ` | `dbo.orders` |
| `mssql_known_syntax_gaps` | has | `DROP ROLE IF ` | `EXISTS` |
| `mssql_third_audit_known_gaps` | absent | `DROP INDEX dbo.users.ix ` | `IF | PK_users` |
| `mssql_known_syntax_gaps` | has | `DROP LOGIN IF ` | `EXISTS` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) AS pvt WHERE pvt.` | `val | col` |
| `mssql_second_audit_known_gaps` | has | `DECLARE @a INT = 1, @b INT = ` | `ABS | GETDATE` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users PIVOT (SUM(id) FOR name IN ([a])) AS pvt WHERE pvt.` | `a` |
| `mssql_second_audit_known_gaps` | has | `DECLARE @t ` | `TABLE | CURSOR` |
| `mssql_second_audit_known_gaps` | clause | `IF 1 = 1 BEGIN ` | `mssql-statement-start` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR XML AUTO, ROOT ('x') ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | clause | `WHILE 1 = 1 BEGIN ` | `mssql-statement-start` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR XML RAW, ELEMENTS XSINIL, ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `BEGIN TRY SELECT 1; END TRY ` | `BEGIN | CATCH` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR JSON PATH, ROOT ('root') ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `END TRY ` | `BEGIN | CATCH` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR JSON PATH, ROOT (` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | absent | `IF 1 = 1 BEGIN SELECT 1; END ` | `ABS | AVG | GETDATE` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR JSON PATH, INCLUDE_NULL_VALUES ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `DELETE dbo.users ` | `WHERE | OUTPUT | WITH` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER, INCLUDE_NULL_VALUES ` | `dbo.orders` |
| `mssql_second_audit_known_gaps` | absent | `DELETE dbo.users ` | `ADD | ALTER | DROP` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR XML RAW, ELEMENTS XSINIL, ` | `ROOT | BINARY BASE64 | TYPE` |
| `mssql_second_audit_known_gaps` | absent | `INSERT INTO dbo.users (id) VALUES (1) ` | `ADD | ALTER` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR SYSTEM_TIME ALL ` | `WHERE | JOIN` |
| `mssql_second_audit_known_gaps` | absent | `INSERT INTO dbo.users (id) VALUES (1), (2) ` | `ADD | ALTER` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR SYSTEM_TIME FROM '2020-01-01' TO '2021-01-01' ` | `WHERE | JOIN` |
| `mssql_second_audit_known_gaps` | empty | `INSERT INTO dbo.users DEFAULT VALUES ` | `empty` |
| `mssql_second_audit_known_gaps` | empty | `INSERT INTO dbo.users (id) EXEC dbo.sp_test ` | `empty` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users FOR SYSTEM_TIME CONTAINED IN ('2020-01-01', '2021-01-01') ` | `WHERE | JOIN` |
| `mssql_second_audit_known_gaps` | has | `SELECT * FROM dbo.users GROUP BY id ` | `HAVING | ORDER BY | OPTION` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM dbo.users INTO #tmp ` | `dbo.orders` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM OPENJSON(@json) WITH (` | `dbo.users | dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `ALTER TABLE dbo.users REBUILD PARTITION = ` | `ALL` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM OPENROWSET(` | `dbo.users | dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, UNIQUE CLUSTERED (id) ` | `WITH | ON` |
| `mssql_audit_known_gaps` | absent | `SELECT * FROM OPENQUERY(` | `dbo.users | dbo.orders` |
| `mssql_second_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, INDEX ix CLUSTERED (id) ` | `WITH | ON` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM OPENJSON(@json) AS j WHERE j.` | `key | value | type` |
| `mssql_second_audit_known_gaps` | has | `SELECT @@` | `ROWCOUNT | IDENTITY | TRANCOUNT | ERROR | VERSION` |
| `mssql_audit_known_gaps` | has | `SELECT * FROM dbo.users GROUP BY id WITH CUBE ` | `HAVING | ORDER BY` |
| `mssql_second_audit_known_gaps` | has | `EXEC dbo.sp_test @a = ` | `ABS | GETDATE` |
| `mssql_second_audit_known_gaps` | has | `CREATE SCHEMA s AUTHORIZATION ` | `dbo` |
| `mssql_second_audit_known_gaps` | has | `CREATE USER u1 FOR LOGIN ` | `sa` |
| `mssql_audit_known_gaps` | has | `SELECT TOP (10) PERCENT WITH TIES ` | `email | id | name` |
| `mssql_second_audit_known_gaps` | has | `DROP USER IF EXISTS ` | `u1` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, UNIQUE (id) ` | `WITH | ON` |
| `mssql_second_audit_known_gaps` | has | `DROP ROLE IF EXISTS ` | `r1` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, PRIMARY KEY (id) WITH (ONLINE = ON) ` | `ON` |
| `mssql_second_audit_known_gaps` | has | `DROP LOGIN IF EXISTS ` | `l1` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (id) ` | `ON` |
| `mssql_second_audit_known_gaps` | has | `DROP TYPE IF EXISTS ` | `dbo.t` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users ADD PRIMARY KEY CLUSTERED (id) ` | `WITH | ON` |
| `mssql_second_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR XML RAW (` | `dbo.orders` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users ADD CONSTRAINT pk PRIMARY KEY CLUSTERED (id) ` | `WITH | ON` |
| `mssql_second_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR XML PATH ('row') ROOT (` | `dbo.orders` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT IDENTITY(1,1) NOT FOR ` | `REPLICATION` |
| `mssql_second_audit_known_gaps` | absent | `SELECT * FROM dbo.users FOR XML PATH ('row') ELEMENTS ` | `dbo.orders` |
| `mssql_audit_known_gaps` | has | `CREATE TABLE dbo.t (id INT ENCRYPTED WITH (ENCRYPTION_TYPE = ` | `DETERMINISTIC | RANDOMIZED` |
| `mssql_second_audit_known_gaps` | has | `ALTER TABLE dbo.users DROP COLUMN name ` | `WITH` |
| `mssql_audit_known_gaps` | absent | `INSERT INTO dbo.users (id) OUTPUT INSERTED.id INTO @t ` | `dbo.orders | dbo.users` |
| `mssql_audit_known_gaps` | absent | `INSERT INTO dbo.users (id) OUTPUT INSERTED.id INTO @t (` | `dbo.orders | dbo.users` |
| `mssql_audit_known_gaps` | has | `INSERT INTO dbo.users (id) VALUES (1), ` | `(` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l1 FROM WINDOWS ` | `WITH` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l WITH PASSWORD = 'x' ` | `MUST_CHANGE | CHECK_POLICY` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l WITH CHECK_POLICY = ` | `ON | OFF` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l WITH CHECK_EXPIRATION = ` | `ON | OFF` |
| `mssql_audit_known_gaps` | has | `CREATE LOGIN l WITH DEFAULT_DATABASE = ` | `app` |
| `mssql_audit_known_gaps` | has | `CREATE VIEW dbo.v WITH SCHEMABINDING, ENCRYPTION, ` | `AS` |
| `mssql_audit_known_gaps` | absent | `CREATE ENDPOINT ` | `TABLE | VIEW | INDEX` |
| `mssql_audit_known_gaps` | has | `ALTER TABLE dbo.users SWITCH PARTITION 1 TO dbo.orders PARTITION 1 ` | `WITH` |
| `mssql_audit_known_gaps` | has | `ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ALL ` | `WITH` |
| `mssql_audit_known_gaps` | has | `GRANT SELECT ON OBJECT::dbo.users TO PUBLIC WITH GRANT OPTION ` | `AS` |
| `mssql_audit_known_gaps` | not_empty | `GRANT SELECT ON USER::` | `not empty` |
| `mssql_audit_known_gaps` | not_empty | `GRANT SELECT ON ROLE::` | `not empty` |
| `mssql_audit_known_gaps` | not_empty | `GRANT SELECT ON SERVER::` | `not empty` |
| `mssql_audit_known_gaps` | has | `DBCC CHECKDB (app) WITH NO_INFOMSGS, ` | `ALL_ERRORMSGS | DATA_PURITY | MAXDOP` |
| `mssql_audit_known_gaps` | has | `RAISERROR (N'x', 16, 1) WITH ` | `LOG | NOWAIT | SETERROR` |
| `mssql_audit_known_gaps` | clause | `IF 1 = 1 ` | `mssql-statement-start` |
| `mssql_audit_known_gaps` | clause | `WHILE 1 = 1 ` | `mssql-statement-start` |

## 6. 说明

- §1–§2 回归用例是脚本按计划表格解析、直接调用补全引擎逐条验证的结果；输入中的 `\n` 按字面反斜杠+n 保留，与计划/测试夹具一致。
- §3.2 的「未匹配到断言」不等于已实现，只表示该 ID 的输入是以省略号/多变体写法记录，未能在 ignore 测试日志中做精确匹配；对应行为请结合 §3.3 的失败断言列表与 §5.x / §6.x 的说明确认。
- §3.3 列出的失败断言即当前尚未实现的功能；`passed=false` 由测试断言的实际引擎输出产生。
