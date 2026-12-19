# 查询框 SQL 语法高亮对齐方案

| 项目 | 内容 |
| --- | --- |
| 文档状态 | 已按 §7 推荐默认方案实施（2026-12-18） |
| 更新日期 | 2026-12-18 |
| 参考实现 | `D:\Code\dbcraft`（Electron + React + CodeMirror 6） |
| 当前实现 | `D:\Code\dbcraft-rust`（egui 0.37 + egui-pop-editors 0.24） |
| 涉及 crate | `crates/dbcraft-sql`、`crates/dbcraft-app` |

## 1. 结论摘要

1. **当前查询编辑器的高亮不是配色问题，而是词法/语义分类问题。**
   - 编辑器通过 `EditorState::new(...).language("sql")` 交给 egui-pop-editors 内置的 syntect `SQL` 语法。
   - 该语法是通用 SQL 语法，不区分 SQLite / MySQL / SQL Server 方言，内置函数白名单极小，也不认识 T-SQL 的 `GETDATE()`、`DATEADD()` 等函数。
   - 实测 `GETDATE()` 完全没有着色；`COUNT` 恰好命中 syntect 的少数函数；`dbo.MyFunc` 被误判为常量色；`NVARCHAR` 被当作关键字而非类型；`12.5` 被拆成三段等。
2. **主题色板本身已经对齐参考项目。**
   - `crates/dbcraft-app/src/fonts.rs` 里的 `syntax.*` 暗色 / 浅色值就是按参考项目 `styles.css` 抄的（关键字、字符串、数字、注释、函数、类型等）。
   - 需要改的是“每个词被归为哪种 `Kind`”，不需要重新设计配色。
3. **编辑器与只读 SQL 预览当前是两套高亮逻辑，结果不一致。**
   - 历史记录详情、对象搜索详情走 `app.rs` 里的手写扫描器 `sql_preview_job`（任意“单词 + 左括号”都当函数），与编辑器结果不同。
   - 建议统一到 `dbcraft-sql` 的一份方言感知高亮词法核心，编辑器和预览共用。
4. **参考项目自身也有覆盖缺口，不建议原样照搬。**
   - 参考项目编辑器使用 `@codemirror/lang-sql` 的方言表，`MSSQLBuiltin` 包含 `getdate`，所以 SQL Server 标签页能高亮 `GETDATE()`。
   - 但参考项目的 MySQL / SQLite 方言 `builtin` 表基本只列了命令行命令，`NOW()`、`datetime()`、`typeof()` 在参考编辑器里其实是普通标识符；同时 MSSQL 的 `LEFT JOIN` 中的 `LEFT` 会被内置函数表误染成函数色。
   - 本项目已有 `dbcraft-sql::function_completions(dialect)` 方言函数表（MySQL 有 `NOW`、`DATE_FORMAT` 等，SQLite 有 `datetime`、`strftime` 等，MSSQL 有 `GETDATE`、`DATEADD` 等），可直接复用并加“后跟 `(` 才算函数”的判定，既覆盖 `GETDATE()`，也避免把 `LEFT JOIN`、`INSERT INTO t (a)` 误判为函数。

## 2. 参考项目 `D:\Code\dbcraft` 的高亮实现

### 2.1 编辑器：CodeMirror 6 + 方言表

- 方言选择：`src/renderer/src/features/editor/SqlEditor.tsx:186-200`
  - `mssql` → `MSSQL`
  - `mysql` / `percona` → `MySQL`
  - `mariadb` → `MariaSQL`
  - `sqlite` → `SQLite`
  - 其它 → `StandardSQL`
- 解析器与样式标签：`node_modules/@codemirror/lang-sql/dist/index.js:613-633`
  - `Keyword → tags.keyword`
  - `Type → tags.typeName`
  - `Builtin → tags.standard(tags.name)`（按函数色渲染）
  - `Bool / Null / Number → tags.bool / tags.null / tags.number`
  - `String / QuotedIdentifier → tags.string / tags.special(tags.string)`
  - `LineComment / BlockComment`
  - `Operator / Semi / Punctuation / ( ) / { } / [ ]` → operator / punctuation / paren / brace / squareBracket
- 高亮 class 映射：`SqlEditor.tsx:212-225`

| 语义 | 参考 class | 暗色 | 浅色 | 说明 |
| --- | --- | --- | --- | --- |
| 关键字 | `.cm-sql-keyword` | `#7dd3fc` | `#0369a1` | keyword |
| 类型 | `.cm-sql-type` | `#f0abfc` | `#9d174d` | typeName |
| 内置函数 | `.cm-sql-function` | `#c4b5fd` | `#6d28d9` | `tags.standard(tags.name)` |
| 数字 / 布尔 / NULL | `.cm-sql-number` | `#fcd34d` | `#b45309` | `bool`、`null`、`number` 共用 |
| 字符串 | `.cm-sql-string` | `#86efac` | `#047857` | 含引号；带引号标识符也走此色 |
| 注释 | `.cm-sql-comment` | `#64748b` 斜体 | `#5b677b` 斜体 | `font-style: italic` |
| 运算符 / 标点 / 括号 | `.cm-sql-operator` | `#cbd5e1` | `#475569` | `operator`、`punctuation`、`paren`、`brace`、`squareBracket` 统一用同色 |
| 非法 | `.cm-sql-invalid` | `#f87171` | `#dc2626` | 波浪下划线 |

颜色定义位置：`src/renderer/src/styles.css:1405-1437`（暗色）、`1439-1465`（浅色）；主题变量 `--text-soft` 为 `#cbd5e1` / `#334155`，但浅色 `.cm-sql-operator` 显式覆盖为 `#475569`。

方言函数表示例：`node_modules/@codemirror/lang-sql/dist/index.js:772-830` 的 `MSSQLBuiltin` 包含 `getdate`、`getutcdate`、`dateadd`、`datediff`、`datediff_big`、`datename`、`datepart`、`isnull`、`cast`、`convert`、`format`、`len`、`left`、`right`、`json_value` 等。

### 2.2 只读预览：`tokenizeSql`

参考项目另有一份手写词法器 `src/renderer/src/utils/sql-highlight.ts`，用于 `SqlPreview.tsx`、`ObjectSearchTab.tsx`、`sql-format.ts`、`sql-mask.ts`，**不是编辑器高亮**：

- 关键字表固定，且把常见类型（`INTEGER`、`VARCHAR`、`DATETIME` 等）也放进关键字表；
- 函数表 `FUNCTIONS`（`:33-41`）包含 `getdate`、`sysdatetime`、`dateadd`、`datediff`、`now`、`curdate`、`date_format`、`strftime`、`julianday` 等，但要求“后面紧跟 `(`”才判为函数；
- 不区分方言，也不区分类型色。

### 2.3 参考实现的两个注意点

1. **CodeMirror 的 `Builtin` 不需要后跟 `(`**。例如 MSSQL 的 `LEFT JOIN` 会先把 `LEFT` 标成 `Builtin`，渲染成函数色；这是参考实现的一个视觉瑕疵。实际输出验证（参考项目源码解析器）：
   - `SELECT LEFT(a,1), LEFT JOIN`（MSSQL）→ 两个 `LEFT` 都是 `Builtin`。
2. **参考编辑器的方言函数覆盖并不完整**。参考项目 MySQL / SQLite 方言的 `builtin` 只有命令行词，实际解析：
   - `SELECT NOW(), GETDATE()`（MySQL）→ `NOW`、`GETDATE` 都是 `Identifier`（普通文本）；
   - `SELECT datetime('now'), typeof(a)`（SQLite）→ 都是 `Identifier`；
   - 只有 MSSQL 的 `GETDATE()` 命中 `Builtin`。

因此本文提出：**对齐参考项目的色板、class 语义和方言关键词/类型覆盖；函数判定比参考更精确（已知方言函数 + 后跟 `(`），函数表覆盖三种方言。**

## 3. 当前 Rust 实现与实测差距

### 3.1 查询编辑器当前链路

- `crates/dbcraft-app/src/app.rs:2487-2489`：

  ```rust
  let editor = EditorState::new(editor_id, sql)
      .language("sql")
      ...
  ```

- `.language("sql")` 走 `vendor/egui-pop-editors/src/highlight/mod.rs:214-223` → `SyntectHighlighter`，使用 syntect 内置 `SQL` 语法。
- syntect 作用域再经 `Kind::of_scope` 前缀表映射为 `Kind`（`vendor/egui-pop-editors/src/highlight/mod.rs:102-149`）。
- egui-pop-editors 实际只按 `EditorTokens::of(ctx).kind(Kind)` 取颜色（`vendor/egui-pop-editors/src/view.rs:271-302`），不区分斜体；注释在编辑器里目前只有颜色、没有斜体。
- `make_editor` 已有 `dialect: Dialect` 参数（`app.rs:2451`）并传给了补全引擎，但高亮没用上它。

### 3.2 主题色板已对齐

`crates/dbcraft-app/src/fonts.rs`：

- 暗色 `72-85`：`syntax.keyword #7dd3fc`、`syntax.string #86efac`、`syntax.number #fcd34d`、`syntax.function #c4b5fd`、`syntax.type #f0abfc`、`syntax.comment #64748b`、`syntax.operator #cbd5e1`、`syntax.punctuation #94a3b8` 等。
- 浅色 `121-134`：对应 `#0369a1`、`#047857`、`#b45309`、`#6d28d9`、`#9d174d`、`#5b677b`、`#475569`、`#64748b`。

和参考 CSS 对照，除 `syntax.punctuation` 之外基本一致；参考项目把标点/括号统一到 `.cm-sql-operator` 颜色（`#cbd5e1` / `#475569`），当前 Rust 的 `syntax.punctuation` 是更暗的 `#94a3b8` / `#64748b`。新方案中 SQL 标点直接映射到 `Kind::Operator` 即可完全对齐参考，不需要改 `fonts.rs` 的全局色板。

### 3.3 实测当前 syntect 输出

用临时探针测试（已删除，不留在工作树）对当前 `SyntectHighlighter::for_language("sql")` 输出检查如下样例：

```sql
SELECT GETDATE(), COUNT(*), dbo.MyFunc(x), CAST(x AS NVARCHAR(10)), 'abc', 123, 12.5, NULL, -- tail
FROM [dbo].[users] WHERE id = 1 AND name LIKE N'foo%';
```

当前结果（`Kind` 对应主题色）：

| 片段 | 当前 Kind | 当前实际效果 | 期望（参考语义） |
| --- | --- | --- | --- |
| `SELECT` | Keyword | 关键字色 | Keyword |
| `GETDATE` | Plain | **无高亮（问题复现）** | Function（函数色） |
| `()` | Punctuation | 暗灰标点 | Operator（参考括号用 operator 色） |
| `COUNT` | Function | 函数色（少数命中） | Function |
| `*` | Operator | 运算符色 | Operator |
| `dbo` / `MyFunc` | Constant | **误染成黄色常亮** | Plain（标识符） |
| `CAST` | Keyword | 关键字色 | Function（`CAST(`） |
| `NVARCHAR` | Keyword | 关键字色 | Type（类型色） |
| `'abc'` | `'` Punctuation + `abc` String + `'` Punctuation | 引号变暗灰、内容绿色 | 整个 `'abc'` 为 String |
| `123` | Number | 数字色 | Number |
| `12.5` | Number `12` + Plain `.` + Number `5` | **小数点两边断开** | 单个 Number `12.5` |
| `NULL` | Keyword | 关键字色 | Constant（数字/常量色，与参考 `[bool,null,number]` 一致） |
| `-- tail` | `--` Punctuation + ` tail` Comment | 注释横线变标点色，且无斜体 | 整个 `-- tail` 为 Comment（斜体为可选增强） |
| `[dbo].[users]` | Plain | 无高亮 | 参考：带引号标识符走 String 色（见 §7 待确认） |
| `;` / `,` | Plain | 无高亮 | Operator（参考标点统一 operator 色） |

### 3.4 只读预览当前链路

`crates/dbcraft-app/src/app.rs:20632` 的 `sql_preview_job` 是另一套手写扫描器：

- 调用点：历史记录详情预览（`app.rs:11555`）、对象搜索定义预览（`app.rs:20416`）。
- 字符串会把引号一起算入 String（这点比编辑器好），注释设置斜体；但：
  - 任意单词后跟 `(` 就判 Function，没有函数白名单，也没有方言区分：`INSERT INTO t (a)` 里的表名 `t` 会被染成函数色；
  - 类型名写在关键字表里，与关键字同色，没有 Type 分类；
  - 没有数字/字符串词法细节的方言差异（反斜杠转义、`#` 注释等）。

## 4. 目标与非目标

### 目标

1. 查询编辑器按当前标签方言高亮：
   - 内置函数如 `GETDATE()`、`DATEADD()`、`NOW()`、`STRFTIME()`、`COUNT()`、`CAST(...)` 显示函数色；
   - 关键字、类型、函数、字符串、数字/常量、注释、运算符/标点都有明确且与参考一致的颜色；
   - 不再出现 `dbo.MyFunc` 被当常量、`12.5` 被拆开、引号变标点色等问题。
2. 方言感知：SQLite / MySQL / MariaDB / SQL Server 使用各自的 keyword / type / function 表。
3. 编辑器和只读预览共用同一套分类结果，避免同一段 SQL 在编辑器与历史/对象搜索预览里颜色不同。
4. 保留原生字符范围覆盖输入（不丢字符、不乱位），未闭合字符串/注释等容错场景可用。
5. 大文件下保持增量/按可见行预算高亮，不阻塞输入与滚动。
6. 不修改现有主题色板（除可选的注释斜体增强），不改变补全行为与数据库执行行为。

### 非目标

- 不做完整 SQL AST / 语法分析 / 语义符号着色（表名、列名、别名仍为普通标识符色）；
- 不实现“任意用户自定义函数 `dbo.MyFunc()` 自动识别为函数”（参考项目编辑器也不识别；见 §7 待确认）；
- 不替换补全引擎、不改动设置项、不新增外部依赖。

## 5. 方案设计

### 5.1 总体结构

在 `dbcraft-sql` 新增纯逻辑高亮模块（建议 `crates/dbcraft-sql/src/highlight.rs`，数据表可放 `highlight/tables.rs`），对外提供：

```rust
pub enum HighlightKind {
    Plain,
    Keyword,
    Type,
    Function,
    String,
    Number,
    Constant,
    Comment,
    Operator,
    Identifier,
}

pub struct HighlightToken {
    pub bytes: Range<usize>,
    pub kind: HighlightKind,
}

pub fn highlight_sql(text: &str, dialect: Dialect) -> Vec<HighlightToken>;
pub fn highlight_line(/* 增量状态版，供编辑器缓存/预算使用 */);
```

- `dbcraft-sql` 不依赖 egui，便于单元测试与后续复用（格式化、对象搜索、预览都可接）；
- `dbcraft-app` 增加一个适配文件（建议 `src/sql_highlight.rs`）：
  - 把 `HighlightKind` 映射为 `egui_pop_editors::highlight::Kind`；
  - 为查询标签实现 `Highlighter` trait，注入 `EditorState`；
  - `sql_preview_job` 改为消费同一套 token 结果。

数据流：

```text
SQL 文本 + 方言 ──> dbcraft-sql::highlight（词法 + 方言表分类）
                        │
                        ├──> app：Highlighter 适配器（按行/缓存/预算）──> egui-pop-editors 查询编辑器
                        │
                        └──> app：sql_preview_job（历史 / 对象搜索只读预览）
```

### 5.2 语义到 `Kind` 的映射（对齐参考色板）

| SQL 语义 | 参考表现 | Rust `HighlightKind` | egui `Kind` | 主题 token（暗 / 浅） |
| --- | --- | --- | --- | --- |
| 关键字 | `.cm-sql-keyword` | `Keyword` | `Kind::Keyword` | `syntax.keyword` `#7dd3fc` / `#0369a1` |
| 类型名 | `.cm-sql-type` | `Type` | `Kind::Type` | `syntax.type` `#f0abfc` / `#9d174d` |
| 内置函数 | `.cm-sql-function` | `Function` | `Kind::Function` | `syntax.function` `#c4b5fd` / `#6d28d9` |
| 数字 | `.cm-sql-number` | `Number` | `Kind::Number` | `syntax.number` `#fcd34d` / `#b45309` |
| `NULL` / `TRUE` / `FALSE` | `.cm-sql-number`（`bool/null` 与数字同色） | `Constant` | `Kind::Constant` | `syntax.constant` `#fcd34d` / `#b45309` |
| 字符串（含引号） | `.cm-sql-string` | `String` | `Kind::String` | `syntax.string` `#86efac` / `#047857` |
| 带引号标识符（`[x]` / `` `x` `` / `"x"`） | `.cm-sql-string`（`special(string)`） | `String`（默认对齐参考，可改配置） | `Kind::String` | `syntax.string` |
| 注释（整段） | `.cm-sql-comment` 斜体 | `Comment` | `Kind::Comment` | `syntax.comment` `#64748b` / `#5b677b` |
| 运算符、标点、括号 | `.cm-sql-operator`（全部同色） | `Operator` | `Kind::Operator` | `syntax.operator` `#cbd5e1` / `#475569` |
| 普通标识符 / 未知词 | 默认文本色 | `Identifier` / `Plain` | `Kind::Plain` | `syntax.plain` `#e2e8f0` / `#0f172a` |
| 语法非法（暂不强制） | `.cm-sql-invalid` 波浪线 | `Plain`（保留扩展） | `Kind::Invalid` | `syntax.invalid` `#f87171` / `#dc2626` |

说明：

- 参考项目标点/括号都走 `.cm-sql-operator`；新方案把 `( ) [ ] { } , ; . :` 及所有运算符都输出为 `Operator`，一次性对齐颜色，无需改动 `fonts.rs`。
- 注释斜体：`egui-pop-editors` 的 `styled_galley` 只按颜色渲染（`view.rs:284-295`），当前编辑器注释不会斜体。若要对齐参考的斜体注释，需要对 vendored `egui-pop-editors/src/view.rs` 做一处小改动：在 `styled_galley` 中当 `r.kind == Kind::Comment` 时设置 `TextFormat.italics = true`；否则接受 v1 编辑器注释仅颜色、无斜体（预览已经斜体）。见 §7 待确认。

### 5.3 方言词表来源与分类优先级

优先复用现有 `dbcraft-sql` 词表，避免与补全形成两套数据：

| 数据 | 现有来源 | 说明 |
| --- | --- | --- |
| 关键字 | `crates/dbcraft-sql/src/completion/keywords.rs` 的 `MSSQL_KEYWORDS` / `MYSQL_KEYWORDS` / `MARIADB_KEYWORDS` / `SQLITE_KEYWORDS`（`dialect_keyword_words(dialect)`，`keywords.rs:208-215`） | 关键字表里混有类型名，分类时先查类型表即可 |
| 函数 | `crates/dbcraft-sql/src/completion/core.rs:1146-1234` 的 `SQL_FUNCTIONS_SQLITE` / `SQL_FUNCTIONS_MYSQL` / `SQL_FUNCTIONS_MARIADB` / `SQL_FUNCTIONS_MSSQL`，已有公开入口 `function_completions(dialect)`（`core.rs:1236-1243`） | MSSQL 已有 `GETDATE`、`SYSDATETIME`、`DATEADD`、`DATEDIFF`、`ISNULL`、`CAST`、`CONVERT` 等；MySQL / SQLite 也有常用函数。可再并入参考项目 `sql-highlight.ts:33-41` 和 `MSSQLBuiltin` 中缺的函数名（如 `CURRENT_TIMESTAMP` 相关由关键字兜底） |
| 类型 | 新增按方言的类型名表；可从 `completion/mssql.rs:256` 的 `DATA_TYPES`、`completion/mysql.rs:1145` 的 `DATA_TYPES`、SQLite 常见类型/亲和类型以及参考 `SQLTypes + 方言补充` 整理 | 需要包含 MSSQL `NVARCHAR`、`DATETIME2`、`UNIQUEIDENTIFIER`、`SQL_VARIANT`、`XML`、`HIERARCHYID` 等；MySQL `TINYINT`、`MEDIUMTEXT`、`JSON`、`ENUM`、`GEOMETRY` 等；SQLite `INTEGER`、`REAL`、`TEXT`、`BLOB`、`NUMERIC` 及兼容类型 |

分类优先级（对单个单词 token，大小写不敏感）：

1. **注释 / 字符串 / 带引号标识符 / 数字**等由词法状态先确定。
2. **内置函数**：单词在方言函数集合中 **且** 后面跳过空白后的下一个字符是 `(` → `Function`。
   - 覆盖 `GETDATE()`、`DATEADD(...)`、`COUNT(*)`、`CAST(...)`、`NOW()`、`datetime('now')`；
   - `LEFT JOIN` 中 `LEFT` 后跟 `J`，不满足 → 落到关键字 `Keyword`，避免参考实现的误染；
   - `INSERT INTO t (a)` 中 `t` 不在函数表 → 标识符，修复当前预览误染；
   - `CAST`、`IF`、`REPLACE`、`LEFT`、`RIGHT`、`YEAR`、`FORMAT` 等在关键字和函数表都出现的词，靠下一个字符自然区分。
3. **类型名**：在方言类型集合中 → `Type`。
   - 先于关键字判断，保证 `NVARCHAR` / `VARCHAR` / `INT` / `DATETIME2` 显示类型色，而不是关键字色。
4. **常量**：`NULL`、`TRUE`、`FALSE`（可按方言扩展 `UNKNOWN`）→ `Constant`。
5. **关键字**：在方言关键字集合中 → `Keyword`。
6. 其它单词 → `Identifier`（显示为 Plain）。
7. `dbo.MyFunc()` 这类不在方言函数表中的名字保持 `Identifier`，与参考编辑器一致（是否开启启发式见 §7）。

> 词表均按大写存储，比较时对 ASCII 大小写折叠即可；中文/Unicode 标识符按普通标识符处理。

### 5.4 词法规则（容错、可处理未完成输入）

| 词法 | 规则 |
| --- | --- |
| 空白 | 不产生 token（或 `Plain`），不参与着色 |
| 行注释 | `--` 到行尾；MySQL / MariaDB 额外支持 `#` 到行尾（参考 `hashComments`） |
| 块注释 | `/* ... */`，允许跨行；T-SQL 支持嵌套块注释，可按参考 tokenizer 维护 depth；未闭合时到文本末尾 |
| 字符串 | 单引号 `'...'`，`''` 表示转义引号；MySQL/MariaDB 支持反斜杠转义与双引号字符串；整个字面量（含引号）为一个 `String` 范围；未闭合时到行尾/文本末尾保持容错 |
| 带引号标识符 | MSSQL `[...]`、MySQL/MariaDB `` `...` ``、SQLite 双引号/反引号/方括号；整个范围（含引号）为一个 token |
| 数字 | 整数、小数 `12.5`、科学计数 `1e10`、`0x...` 等；小数点不再被拆开；一个数字整体为 `Number` |
| 标识符 | 首字符为字母/下划线/非 ASCII 字符（中文可用），后续允许数字、`_`、`$`；`@var`、`@@version`、`#temp`、`##temp` 按标识符/特殊变量处理（参考项目特殊变量默认不着色，v1 保持 Plain） |
| 运算符/标点 | `+ - * / % = <> != < > <= >= & | ^ ~` 等以及 `( ) [ ] { } , ; . :` 统一 `Operator`（对齐参考 `.cm-sql-operator`）；`. ` 作为限定符标点也是 `Operator` |
| 覆盖不变量 | token 字节范围必须有序、不重叠、在 UTF-8 字符边界上；拼接所有 token 可无损还原输入 |

方言差异开关可放在一个内部 `DialectRules` 里：`hash_comments`、`backslash_escapes`、`double_quoted_strings`、`bracket_identifiers`、`backtick_identifiers`、`nested_block_comments` 等，由 `Dialect` 映射得到。

### 5.5 查询编辑器接入（`egui-pop-editors`）

egui-pop-editors 已有公开的自定义高亮入口：

- `EditorState::highlighter(Box<dyn Highlighter>)`（`vendor/egui-pop-editors/src/model.rs:258-262`）；
- `Highlighter` trait：`name`、`edited(line)`、`highlight(buffer, lines, budget)`、`ready(line)`（`vendor/egui-pop-editors/src/highlight/mod.rs:165-188`）；
- `Run { bytes: Range<usize>, kind: Kind }`。

接入方式：

1. 在 `crates/dbcraft-app/src/sql_highlight.rs` 实现 `SqlHighlighter { dialect, cache, state }`。
2. `make_editor`（`app.rs:2487-2489`）把 `.language("sql")` 改为：

   ```rust
   let editor = EditorState::new(editor_id, sql)
       .highlighter(Box::new(SqlHighlighter::new(dialect)))
       ...
   ```

   `dialect` 参数 `make_editor` 已经有，创建标签、重建编辑器路径都传了它，无需改调用方。
3. `SqlHighlighter::highlight` 按 `Highlighter` 契约工作：
   - 内部缓存每行的 `Runs`（`Arc<[Run]>`）及行级词法状态（未闭合块注释/字符串的跨行状态）；
   - 只在预算 `budget` 内从已知状态向请求的可见行推进；未到达的行返回 `None`，编辑器会先画普通文本并在后续帧再高亮，行为与现有 `SyntectHighlighter` 一致；
   - `edited(line)` 从该行起丢弃缓存与后续状态，重新计算（类似 `SyntectHighlighter` 的 checkpoint/frontier，可设每 64 行存一个词法状态检查点）；
   - 对空行、超长单行（避免每帧全量扫描）保持有界工作；换行样式 `\r\n` 按行文本处理。
4. 颜色完全交给 `EditorTokens::of(ctx)` 按 `Kind` 取值，切暗/浅主题不需要重建编辑器。

### 5.6 只读预览接入

- `sql_preview_job` 增加 `dialect: Dialect` 参数，内部不再手写扫描，改调用 `dbcraft_sql::highlight_sql(text, dialect)`，按 token 的 `HighlightKind` 取 `EditorTokens` 颜色并追加 `LayoutJob`：
  - 搜索词命中的高亮背景逻辑保留（现有 `append_highlighted`）；
  - 注释继续 `italics = true`（预览已有行为）；
  - `HighlightKind::Operator` 覆盖标点/括号，颜色与编辑器一致。
- 调用点补传方言：
  - 历史详情 `app.rs:11555`：`HistoryEntry.dialect` 字符串（`"MySQL"` / `"MSSQL"` / `"SQLite"` 等）解析为 `Dialect`，未知或为空回退默认方言；
  - 对象搜索定义预览 `preview_code_state`（`app.rs:20379` / `20416`）：从当前连接 `ConnectionKind` / 当前标签方言传入 `Dialect`（搜索窗口上下文已有 `connection_kind`，可复用现有连接类型到 `Dialect` 的映射）。

### 5.7 性能与缓存

- `dbcraft-sql::highlight` 为无状态纯函数，便于测试和预览复用；
- 编辑器侧 `SqlHighlighter` 做行缓存 + 词法状态检查点 + budget，保证每帧只处理可见区域附近，长脚本（数千行）与滚动场景不卡顿；
- 单行高亮复杂度 \(O(n)\)，词表查找使用排序数组二分或 `OnceLock<HashSet<&'static str>>`，无正则回溯风险。

### 5.8 不修改项

- `crates/dbcraft-app/src/fonts.rs` 的 `syntax.*` 色值不改；
- 补全引擎、`SqlAssist`、查询执行、结果网格、导出逻辑不改；
- 不删除 `egui-pop-editors` 的 syntect 功能（其它编辑器代码仍可能使用）；
- 不新增第三方 crate 依赖。

## 6. 测试与验收

### 6.1 单元测试（`dbcraft-sql` 新增 highlight 模块）

- 方言分类：
  - MSSQL：`GETDATE()`、`DATEADD(day,1,d)`、`CAST(x AS NVARCHAR(10))`、`COUNT(*)` 为 Function；`NVARCHAR` 为 Type；`SELECT`、`FROM`、`WHERE`、`LEFT JOIN` 为 Keyword；`NULL`/`TRUE` 为 Constant；
  - MySQL：`NOW()`、`DATE_FORMAT(d,'%Y')` 为 Function；`` `db`.`t` `` 带引号标识符；`# comment` 行注释；`LEFT JOIN` 为 Keyword；
  - SQLite：`datetime('now')`、`typeof(a)`、`strftime(...)` 为 Function；`AUTOINCREMENT` 为 Keyword；双引号标识符；
  - MariaDB 使用 MariaDB 关键字/函数表。
- 词法容错：字符串 `'O''Brien'`、MySQL `\'` 转义、多行未闭合 `/*`、未闭合单引号、中文标识符、CRLF、数字 `12.5` / `1e10` / `0x1F`。
- 优先级：`LEFT JOIN` 不误判函数，`LEFT(a,1)` 是函数；`INSERT INTO t (a)` 中 `t` 不是函数；`dbo.MyFunc()` 保持标识符（按默认策略）；类型优先于关键字；函数要求后跟 `(`。
- 不变量：所有 token 范围有序不重叠、UTF-8 边界合法、拼接还原输入；未知词为 `Identifier`/`Plain`。

### 6.2 适配器测试（`dbcraft-app`）

- `SqlHighlighter::highlight` 输出 `Run` 与 `Kind::Function/Type/Keyword/Operator/String/Comment` 映射正确；
- `edited(line)` 后从修改行起失效缓存；多行块注释跨行状态正确；超出 budget 的行返回 `None`，后续再调用可补齐；
- `sql_preview_job` 生成的分段颜色与编辑器一致（至少覆盖 `GETDATE()`、`NVARCHAR`、`--` 注释、标点）。

### 6.3 手工验收清单

- 暗色 / 浅色主题分别检查 SQLite、MySQL、MSSQL 标签页；
- 输入以下 SQL 观察颜色：
  ```sql
  SELECT GETDATE(), DATEADD(day, 1, created_at),
         CAST(amount AS DECIMAL(18,2)), COUNT(*) AS cnt,
         'ok' AS tag, 12.5, NULL
  FROM [dbo].[orders] o
  WHERE o.status = 'active' -- 只看已支付
  ```
- 断言：`GETDATE`、`DATEADD`、`CAST`、`COUNT` 为函数色 `#c4b5fd` / `#6d28d9`；`DECIMAL` 为类型色 `#f0abfc` / `#9d174d`；`SELECT/FROM/WHERE` 为关键字色；字符串整体绿色；`12.5` 一个数字色；注释整段灰色；括号/逗号/分号与运算符同色；`[dbo].[orders]` 按确认策略显示（默认参考色绿色或普通文本）；
- 在历史记录详情、对象搜索预览查看同一 SQL，颜色应与编辑器一致；
- 打开数百/上千行 SQL 文件，输入与滚动无明显掉帧，未解析完的行先显示普通文本；
- `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 通过。

## 7. 待确认点（已按推荐默认实施）

1. **带引号标识符的颜色**：参考项目把 `[dbo].[users]` / `` `db`.`t` `` 当成 `tags.special(tags.string)`，使用字符串绿色；本次按默认对齐参考（绿色）。建议默认对齐参考（绿色）；如果觉得容易和字符串混淆，可改为普通文本色。
2. **用户自定义函数 `dbo.MyFunc()`**：参考项目编辑器不高亮（只有方言内置函数）。建议保持参考行为：仅内置函数表 + 后跟 `(` 才显示函数色；不采用“任意 `word(` 都算函数”的启发式（当前预览就是后者，会误伤 `INSERT INTO t (a)`）。
3. **编辑器注释斜体**：参考项目注释斜体；当前 egui-pop-editors 编辑器只按颜色渲染。是否接受对 vendored `egui-pop-editors/src/view.rs` 做一处小改动以支持 `Kind::Comment` 斜体（不影响其它 kind），还是 v1 先只保证颜色、斜体仅保留在预览？建议一起改，改动小且视觉对齐更完整。

## 8. 实施顺序（评审通过后）

1. **P0：`dbcraft-sql` 高亮核心**：新增 `highlight` 模块、方言表（复用 `function_completions` / `dialect_keyword_words` + 类型表）、词法状态机与单元测试。
2. **P0：编辑器接入**：`SqlHighlighter` 适配器 + `make_editor` 使用 `.highlighter(...)`，解决 `GETDATE()` 等问题。
3. **P1：预览统一**：`sql_preview_job` 改用同一核心并透传方言。
4. **P2：视觉收尾**：根据确认结果处理带引号标识符颜色与注释斜体（vendored egui-pop-editors 小改）。
5. **验证**：补应用层测试、跑 workspace 测试与 clippy、生成暗/浅色对照截图（必要时更新 `docs/PROGRESS.md` 的验证记录）。
