# 查询结果区样式与交互参考（以 `D:\Code\dbcraft` 为准）

> 目的：先完整记录参考项目（Electron + React）查询结果区是怎么做结构和样式的，作为后续 `dbcraft-rust` 对齐查询结果样式的依据。本文只整理参考实现，不改代码。

## 1. 参考源码索引

| 模块 | 文件 | 关键位置 |
| --- | --- | --- |
| 工作区布局 / 结果区 JSX | `src/renderer/src/components/Workspace.tsx` | `result-pane`、`result-view-tabs`、`script-results` |
| 查询结果数据模型 | `src/renderer/src/types.ts` | `RunState`、`RunStatement`、`ResultView` |
| 执行结果转视图模型 | `src/renderer/src/App.tsx` | `toRunStatement`、`runQuery`、`resultViews` |
| 结果网格 | `src/renderer/src/features/grid/ResultGrid.tsx` | `ResultGrid`、`gridColumns`、`cellProperties`、右键菜单 |
| 结果区 / 网格样式 | `src/renderer/src/styles.css` | `.result-pane`、`.grid-host`、`.script-results` 等 |
| 结果视图 tab 样式 | `src/renderer/src/explain.css` | `.result-view-tabs`、`.result-view-tab` |
| 主进程脚本执行协议 | `src/shared/ipc-contract.ts` | `QueryResult`、`QueryScriptStatement`、`QueryScriptResult` |
| 脚本逐条执行 | `src/main/services/ConnectionManager.ts` | `executeScript` 循环 |

---

## 2. 整体布局结构

```text
workspace
├─ tabbar（38px）
└─ split-area（纵向 flex）
   ├─ editor-pane（顶栏 38px + SQL 编辑器）
   ├─ pane-splitter（7px 可拖动分隔条）
   └─ result-pane（flex: 1，纵向 flex）
      ├─ pane-toolbar（38px）
      │  ├─ result-view-tabs：结果 / 执行计划（仅 SQL 标签）
      │  └─ pane-hint / badge 状态摘要
      ├─ ExplainPlanView（仅「执行计划」视图）
      ├─ table-pager（仅表数据页）
      └─ 结果内容区
         ├─ result-running（执行中占位）
         ├─ result-error（顶层错误）
         ├─ result-messages（驱动消息）
         ├─ script-results（多语句纵向堆叠卡片）
         ├─ grid-empty（单条 change 语句成功）
         └─ ResultGrid（单条 SELECT / 多结果集）
```

### 2.1 分栏与尺寸

- `.split-area`：`display: flex; flex-direction: column; min-height: 0; overflow: hidden;`
- `.editor-pane`：`flex: 0 0 38%`，`min-height: 170px`。
- 默认编辑器占比：`DEFAULT_EDITOR_RATIO = 0.38`；拖动时按容器高度换算并限制在 `0.1 ~ 0.9`，同时保证上下两侧最小高度（结果区 `MIN_PANE_HEIGHT = 120`，编辑器 `MIN_EDITOR_PANE_HEIGHT = 170`）。
- 分栏比例持久化到 `localStorage['dbcraft.editorRatio']`；双击分隔条恢复 `0.38`。
- `.pane-splitter`：`flex: 0 0 7px`，中间一条 2px 分隔线（`::before`），悬停变主题强调色 `--accent`，cursor 为 `row-resize`。
- CSS 中存在 `.editor-pane { flex: 0 0 38%; }` 兜底，但实际运行时由内联 `flexBasis: editorRatio * 100%` 覆盖。
- `Ctrl+R`（可配置）按标签切换结果面板隐藏；当前标签执行新查询时自动展开，切换标签不影响其他标签的隐藏状态。

---

## 3. 主题色与字体

### 3.1 基础 Token（styles.css `:root` / `[data-theme='light']`）

| Token | 深色 | 浅色 | 用途 |
| --- | --- | --- | --- |
| `--bg` | `#0b1120` | `#f1f5f9` | 页面 / 网格底色 |
| `--bg-elevated` | `#0f172a` | `#ffffff` | 卡片、表头背景 |
| `--panel` | `#0d1526` | `#f8fafc` | 面板 |
| `--panel-soft` | `#111c30` | `#e2e8f0` | 悬停 / 激活 tab 背景 |
| `--border` | `#1e293b` | `#cbd5e1` | 普通边框 |
| `--border-strong` | `#334155` | `#94a3b8` | 空态虚线框、菜单边框 |
| `--text` | `#e2e8f0` | `#0f172a` | 主文字 |
| `--text-soft` | `#cbd5e1` | `#334155` | 次级文字 |
| `--muted` | `#94a3b8` | `#475569` | 弱文字 / 表头 |
| `--faint` | `#64748b` | `#5b677b` | 最弱提示文字 |
| `--accent` | `#38bdf8` | `#0284c7` | 强调 / 聚焦 |
| `--accent-strong` | `#0ea5e9` | `#0369a1` | 强调强色 |
| `--ok` | `#34d399` | `#047857` | 成功 |
| `--warn` | `#fbbf24` | `#b45309` | 警告 |
| `--danger` | `#f87171` | `#dc2626` | 错误 / 危险 |

字体栈：`Inter, "Segoe UI", "Microsoft YaHei", system-ui, -apple-system, sans-serif`，全局 `font-size: 13px`；SQL / 错误元信息等使用 `Cascadia Code, JetBrains Mono, Consolas, Microsoft YaHei, monospace`。

### 3.2 状态徽标（`.badge`）

- `.badge`：`padding: 2px 7px; border-radius: 999px; font-size: 10px; white-space: nowrap;`
- `.badge-ok`：成功，深色 `rgba(52,211,153,.12)` 底 + `#6ee7b7` 字；浅色字 `#047857`。
- `.badge-warn`：超时 / 取消，深色 `rgba(251,191,36,.12)` + `#fcd34d`；浅色字 `#92400e`。
- `.badge-danger`：失败，深色 `rgba(248,113,113,.14)` + `#fca5a5`；浅色字 `#b91c1c`。
- `.badge-info`：信息，蓝底蓝字。
- `.pane-hint`：`color: var(--faint); font-size: 11px;` 用于工具栏摘要。

---

## 4. 结果区工具栏（`.pane-toolbar.result-pane-toolbar`）

- 高度固定 `38px`（`height: 38px; flex: 0 0 38px`），左右 `padding: 0 10px`，`gap: 9px`，底部 1px 边框，背景深色 `rgba(15,23,42,0.66)` / 浅色 `rgba(248,250,252,0.92)`。
- 左侧：
  - SQL 标签显示 `.result-view-tabs`：只有 **结果** / **执行计划** 两个按钮。
  - 表数据页等非 SQL 标签显示加粗标题 `表数据` / `结果`。
- `.result-view-tabs`：`display: flex; gap: 2px;`
- `.result-view-tab`：`padding: 3px 10px; border: 1px solid transparent; border-radius: 5px; background: transparent; color: var(--muted); font-size: 12px;`
  - hover：文字变 `--text`。
  - `.is-active`：边框 `--border`、背景 `--panel-soft`、文字 `--text`。
- 视图状态是 **按标签保存** 的：`resultViews: Record<tabId, 'results' | 'plan'>`，默认 `results`；执行普通查询时强制回到 `results`（`App.tsx` 2702-2703）。
- 标签页执行计划或关闭标签时清理对应 `resultViews` 记录。

### 4.1 工具栏右侧状态摘要规则

按 JSX 中的三元优先级从高到低：

1. `showPlan`：
   - 执行计划运行中：内联 spinner + `正在分析执行计划…`
   - 失败：`执行计划失败`（danger badge）
   - 有结果：`{已执行条数} / {总条数} 条 · 成功 {n}[ · 失败 {m}] · {elapsedMs} ms`
   - 空：`尚未生成执行计划`
2. `running`：内联 spinner + `执行中…`
3. 多语句脚本 `scriptStatements`：
   - `{已执行条数} / {scriptTotal ?? 已执行条数} 条 · 成功 {n}[ · 失败 {m}] · {各条 elapsedMs 之和} ms`
4. 顶层错误：`执行失败`（danger badge）
5. 单条 change 语句：`执行成功 · {changes ?? 0} 行受影响 · {elapsedMs} ms`
6. 单条 select 且已执行：`{rowCount} 行 · {elapsedMs} ms`
7. 其他：`尚未执行`

> 参考实现的查询结果工具栏没有「导出」下拉；导出入口在网格右键菜单的「导出选中区域…」，打开 `ExportDialog`。

---

## 5. 查询结果数据模型

`types.ts` / `ipc-contract.ts`：

```ts
type ResultView = 'results' | 'plan';

interface RunStatement {
  sql: string;
  columns: QueryColumn[];     // { name, declaredType }
  rows: QueryCell[][];        // string | number | boolean | null
  rowCount: number;
  elapsedMs: number;
  statementType: 'select' | 'change' | null;
  changes: number | null;
  error: string | null;
  errorMeta: string | null;   // code / SQLSTATE / errno 等
  errorHint: string | null;   // 错误建议
  canceled?: boolean;
  timedOut?: boolean;
}

interface RunState {
  // 单语句字段（多语句时顶层保存第一条可用 SELECT，兼容状态栏）
  columns, rows, rowCount, elapsedMs, statementType, changes;
  executedAt: number | null;
  error, errorMeta, errorHint;
  statements?: RunStatement[]; // 多语句逐条结果
  scriptTotal?: number;        // 请求语句总数（失败/取消时可能大于已执行数）
  messages?: QueryMessage[];   // 单条查询驱动消息：{ level, text }
}
```

- 多语句脚本：渲染层先按方言 `splitSqlStatements`，主进程 `executeScript` 逐条执行，遇错 / 取消 / 超时停止，返回 `statements[]` 与 `total`。
- 单条 SQL 返回多个结果集（如 MSSQL 批量 SELECT）：`resultSets` 展开为多个 `RunStatement`（第一条带耗时，其余 0），后续一样进入堆叠路径。
- 结果视图模型 `toRunStatement` 统一补齐 `error / errorMeta / errorHint / canceled / timedOut`。

---

## 6. 结果内容区的状态与渲染顺序

`Workspace.tsx` 中 `!showPlan` 时的渲染结构：

1. **执行中**（`running`）
   - 整块 `.result-running`，不再保留上一次结果。
   - 居中纵向排列：18px loading 圆环 + 加粗 `执行中…` + `正在等待数据库返回结果`。
   - 样式：`margin: 8px 10px 10px; border: 1px dashed var(--border-strong); border-radius: 8px; background: rgba(15,23,42,.45)`（浅色为白色 60%）；spinner 2px 圆环，顶边 `--accent`，0.8s 线性旋转。
   - 工具栏行内另有一个 11px 的小 spinner。

2. **顶层错误**（`run.error && !scriptStatements`）
   - `.result-error`：`margin: 8px 10px 0; padding: 7px 10px; border: 1px solid rgba(248,113,113,.3); border-radius: 7px; background: rgba(248,113,113,.08); color: #fecaca; font-size: 12px;`
   - 内部纵向排列：错误文本、`.result-error-meta`（10px 等宽、`rgba(254,202,202,.65)`）、`.result-error-hint`（11px `#fde68a`，前缀 `建议：`）。
   - 浅色主题：边框红加深、底色 `rgba(220,38,38,.06)`、文本 `#b91c1c`、hint `#92400e`。

3. **驱动消息**（`run.messages`）
   - `.result-messages`：`padding: 10px 12px; gap: 8px; overflow: auto;`
   - 每条 `.result-message-note`：`color: var(--muted); font-size: 12px;`
   - `level === error` 加 `.is-error`、`warn` 加 `.is-warn`。

4. **多语句结果**（`scriptStatements`）
   - `.script-results`：纵向滚动容器，`padding: 10px 12px; gap: 10px; overflow: auto;`
   - 每条语句一张 `.script-result` 卡片（见第 7 节）。

5. **单条 change 语句成功且无列**
   - `.grid-host > .grid-empty`：居中图标 + `执行成功` + `{changes} 行受影响 · {elapsedMs} ms`。
   - `.grid-empty`：`height: 100%; border: 1px dashed var(--border-strong); border-radius: 8px; background: rgba(15,23,42,.45)`（浅色白色 60%）；`strong` 12px 600 `--muted`，说明文字 11px。

6. **单条 SELECT / 表数据**
   - 直接渲染 `ResultGrid`，普通查询结果只读，表数据页可编辑。

---

## 7. 多语句结果卡片（参考实现的核心样式）

> **注意**：参考项目当前版本 **没有独立的「响应」页签**。所有语句都按顺序纵向堆叠在「结果」视图内，每条语句一张卡片；非结果集语句（SET / UPDATE / DDL 等）卡片只显示头部响应信息，不渲染网格。

### 7.1 卡片结构

```text
section.script-result [.is-error]
├─ div.script-result-resizer.is-top（仅可调整的 SELECT 卡片显示）
├─ div.script-result-head
│  ├─ span.script-result-index      结果 {index + 1}
│  ├─ span.badge {badge-ok|badge-danger|badge-warn}   成功 / 失败 / 超时 / 已取消
│  ├─ span.script-result-meta       响应摘要
│  └─ code.script-result-sql        单行 SQL 预览（右对齐，超长省略，hover title 全文）
├─ div.result-error.script-result-error（仅失败语句）
├─ ResultGrid（仅成功且 statementType=select 且 columns.length > 0）
└─ div.script-result-resizer（底部高度拖动手柄）
```

### 7.2 字段与文案规则

- 状态：
  - `statement.timedOut` → `超时`（warn）
  - `statement.canceled` → `已取消`（warn）
  - `failed` → `失败`（danger）
  - 否则 → `成功`（ok）
- 响应摘要 `meta`：
  - `statementType === 'change'` → `{changes ?? 0} 行受影响 · {elapsedMs} ms`
  - `statementType === 'select'` → `{rowCount} 行 · {elapsedMs} ms`
  - 其他 → `{elapsedMs} ms`
- SQL 预览：`statement.sql.replace(/\s+/g, ' ').trim().slice(0, 180)`，完整 SQL 放 `title`。
- 失败卡片：
  - 卡片边框 `--danger`。
  - 内嵌 `.result-error` 去掉外边距/边框/背景，只保留错误文本 + meta + hint，和卡片头无缝堆叠。
- 部分执行：若 `scriptStatements.length < run.scriptTotal`，在列表末尾追加 `.result-message-note`：
  `已在第 {已执行条数} 条后停止，后续 {剩余条数} 条未执行。`

### 7.3 卡片样式

- `.script-result`：`display: flex; flex-direction: column; overflow: hidden; border: 1px solid var(--border); border-radius: 8px; background: var(--bg-elevated);`
- `.script-result-head`：`min-height: 30px; padding: 4px 10px; gap: 8px; border-bottom: 1px solid var(--border); background: rgba(15,23,42,.45)`；浅色 `rgba(248,250,252,.9)`；字体 12px。
- `.script-result-index`：`color: var(--text-soft); font-weight: 600; font-variant-numeric: tabular-nums;`
- `.script-result-meta`：`color: var(--muted); font-size: 12px; white-space: nowrap;`
- `.script-result-sql`：`margin-left: auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--faint); font-family: 等宽; font-size: 11px;`

### 7.4 多结果集网格高度

- 默认自适应：`scriptGridHeight(rowCount) = min(460, max(180, rowCount * 28 + 56))`。
- `ResultGrid` 传入内联 `style={{ height, flex: '0 0 auto' }}`，高度由卡片控制、内部滚动，避免多个大结果撑爆面板。
- 高度调整手柄 `.script-result-resizer`：
  - `flex: 0 0 9px; cursor: row-resize;`
  - `::after` 居中 42×3px 圆角条，默认 `--border-strong`，hover 变 `--accent`。
  - 上下拖动范围限制 `120 ~ 1600px`（`MIN_SCRIPT_RESULT_HEIGHT / MAX_SCRIPT_RESULT_HEIGHT`）。
  - 只有「成功 + select + 有列」的卡片可调整；顶部手柄仅当前一条与上一条都可调整时显示。
  - 第一条卡片上沿拖动联动编辑器/结果分栏比例（压缩编辑器、结果长高）；其余卡片上沿拖动时当前卡片变高、上一张等量变矮，下沿保持不动；下沿拖动只改当前卡片高度。
  - 双击下沿/上沿恢复按行数自适应高度；第一条上沿双击同时恢复拖动前的编辑器比例。
  - 拖动高度按 `tabId:index` 存在内存状态；同一标签重新执行后清空，重新按行数自适应。

---

## 8. 结果网格 `ResultGrid` 样式与行为

### 8.1 容器与网格主题

- 外层 `.grid-host`：`flex: 1; min-height: 0; padding: 8px 10px 10px; position: relative;`
- 单结果/表数据时填满结果面板；多语句时 `height` 固定、`flex: 0 0 auto`。
- `revo-grid`：
  - `height: 100%; border: 1px solid var(--border); border-radius: 8px; overflow: hidden;`
  - CSS 变量映射：
    - 背景 `--bg`，前景 `--text`，文本 `--text-soft`
    - 网格线 / 单元格边框 `--border`
    - 表头背景 `--bg-elevated`，表头字 `--muted`
    - 行悬停 `--panel-soft`
    - 行号头背景 `--bg-elevated`，行号字 `--faint`
    - 聚焦单元格背景 `rgba(56,189,248,.1)`，主色 `--accent-strong`
- 空态（无列）：`.grid-empty` 居中图标 + `还没有结果` + 说明文字，虚线边框、圆角 8。

### 8.2 单元格展示

- `NULL`：`.grid-cell-null`，`color: #64748b; font-style: italic;`，title `NULL`。
- 数字：`.grid-cell-number`，右对齐、`font-variant-numeric: tabular-nums`。
- 日期类（声明类型含 `date|time|year`）：`.grid-cell-date`，右对齐 + tabular-nums。
- 长文本（length > 120）：普通查询结果只读时 title 预览（最多 4096 字符加 `…`）；只读结果加 `.grid-cell-long`（`cursor: zoom-in`），双击打开完整值查看器。
- 粘贴校验错误：`.grid-cell-invalid` 红底 + 1px 内描边，浅色主题用更深的红；title 显示原因。
- 编辑态输入控件：`textarea / select / .grid-typed-editor` 占满单元格、`padding: 4px`、背景 `--bg`、文字 `--text`。

### 8.3 列头与列布局

- 列默认宽度：基于前 50 行内容估算，`clamp(120, name.length * 9 + 56, 360)`，内容宽度按 `字符数 * 8 + 28`。
- 双击列头右边界自适应列宽：canvas 实测字体宽度，范围 `60 ~ 1800px`；结果写入列布局。
- 列头文案：排序箭头（表数据页服务端排序时显示 `↑/↓` + 序号）+ 必填列后缀 ` *`。
- 列头 hover：title 拼接 `列名 · 声明类型 · 必填 · 点击列头选中整列`（声明类型没有则不伪造）。
- 普通查询结果：列头点击 **选中整列**，不做本地排序；表数据页列头点击交给上层生成服务端 `ORDER BY`（Shift 多列）。
- 列布局面板（仅带 `layoutKey` 的表数据页显示）：右上角 `<details>` 摘要「列」，面板 220px 宽、圆角 8、阴影；可设置「固定前 N 列（0~5）」、勾选隐藏列、重置列宽与隐藏；按 `dbcraft.gridLayout.{layoutKey}` 持久化。
- 普通查询结果不持久化布局，默认不固定列。

### 8.4 选择 / 复制 / 右键菜单

- RevoGrid 开启 `range`、`useClipboard`、`resize`、`rowHeaders`、`filter`、`readonly={!editable}`。
- 左上角行号表头空白角落点击 = 全选整表（Excel 习惯）。
- 右键菜单（`.context-menu`：固定定位、padding 4、1px `--border-strong`、圆角 8、背景 `--bg-elevated`、阴影；item padding `6px 10px`、12px、hover `--panel-soft`）：
  - `复制区域（TSV）`
  - `复制单元格`
  - `查看单元格…`（需要 `onViewCell`）
  - `导出选中区域…`（需要 `onExportRange`）
  - `设为 NULL`（仅可编辑且非只读列）
  - `使用默认值`（仅可编辑且新增行）
- 复制成功显示 `.grid-copy-toast`：顶部居中胶囊提示，`background: var(--panel); border: 1px solid var(--border); box-shadow: 0 6px 18px rgba(0,0,0,.28)`。

---

## 9. 表数据页（共用结果区）差异点

- 非 SQL 标签工具栏只显示 `表数据` 标题，不显示结果/计划 tab。
- 工具栏下方多一行 `.table-pager`（`padding: 6px 10px; border-bottom: 1px solid var(--border); background: rgba(15,23,42,.5); font-size: 12px; gap: 8px`）：表名、刷新、上一页/下一页、每页条数、排序字段/方向/清除排序、过滤条件 chip、编辑操作、自动提交/提交前确认/跳过冲突、提交修改/回滚。
- 表数据网格可编辑，有自动持久化列布局面板；普通查询结果不可编辑、无布局面板。

---

## 10. 参考实现中的关键行为汇总

1. 查询执行时结果区先清空旧结果，显示统一执行中占位；工具栏同时显示状态摘要与 spinner。
2. 每次在某个标签执行普通查询，该标签结果视图强制回到「结果」。
3. 多语句不再用下拉/页签切换单条，而是按语句顺序纵向堆叠卡片；每条语句独立显示成功/失败、响应摘要、SQL 预览、错误详情与网格。
4. 非结果集语句只显示卡片头（响应信息）；结果集语句在卡片内嵌各自限高的只读 `ResultGrid`。
5. 多语句卡片高度按行数自适应（`180~460px`），可拖动上/下沿调高（`120~1600px`），双击恢复；重新执行后清空拖动高度。
6. 执行失败后停止后续语句，并在列表末尾提示剩余未执行条数。
7. 结果网格通过 RevoGrid 统一主题变量、单元格类型样式、列头交互、右键菜单与列布局面板实现。
8. 普通查询结果列头点击选整列；表数据页列头点击做服务端排序。

---

## 11. 与当前 `dbcraft-rust` 的差异 / 待确认

以下为当前 Rust 实现与参考项目的明显差异，后续对齐前需要确认取舍：

1. **「响应」独立页签**：参考项目没有单独的「响应」tab，响应信息放在每条多语句卡片头部，且所有语句（包括 `SET`）都作为 `结果 N` 卡片展示。当前 Rust 已按前面需求把结果集与响应拆成「结果 / 响应 / 执行计划」三个 tab。若要完全对齐参考样式，需要决定是保留独立响应 tab，还是改回参考的统一卡片堆叠；或保留 tab 但让每条响应仍采用参考 `.script-result` 卡片样式。
2. **单结果与多结果形态**：
   - 参考：单条 SELECT 直接铺满 `ResultGrid`；单条 change 用 `.grid-empty` 居中显示「执行成功 / N 行受影响」；多条时统一卡片堆叠。
   - Rust：目前多语句结果头是标题行 + 表格，不是带边框/圆角的卡片；缺少卡片级边框、背景与拖动高度等视觉。
3. **工具栏左侧 tab 数量**：参考只有「结果 / 执行计划」两个；当前 Rust 多一个「响应」。
4. **状态摘要文案**：参考单条 change 为 `执行成功 · N 行受影响 · ms`，单条 select 为 `N 行 · ms`，多语句为 `成功数 / 总数 条 · 成功 n [· 失败 m] · ms`；当前 Rust 单条 change 文案为 `影响 N 行`、多语句使用 `success / total 条 · 成功 success` 等，需逐项核对。
5. **错误信息**：参考显示错误文本 + 错误元信息（`code / SQLSTATE / errno`）+ 建议 hint；当前 Rust 仅错误文本。
6. **视图状态作用域**：参考 `resultViews` 按标签独立；当前 Rust `show_plan` 是全局状态，切换标签会重置。
7. **结果高度拖拽**：参考每个多语句卡片可拖动上下沿，双击恢复，首条上沿联动编辑器分栏；当前 Rust 固定自适应高度，无拖动。
8. **导出入口**：参考通过网格右键「导出选中区域…」导出，导出弹窗支持多结果集切换、加载全部、流式进度/取消；当前 Rust 在结果工具栏提供「导出」菜单。
9. **列布局面板与右键菜单细节**：参考表数据页有列面板、自动列宽、复制 toast 等；Rust 当前有部分能力但样式和交互不完全一致。
10. **空态文案**：参考 `还没有结果 / 连接 SQLite 后执行查询，结果会显示在这里。`；当前 Rust 为 `执行查询后显示结果`（SQL 标签）。

> 下一步：在确认第 11 节的取舍后，再按本文第 2~8 节的尺寸、颜色、结构和文案逐项修改 Rust 查询结果区。
