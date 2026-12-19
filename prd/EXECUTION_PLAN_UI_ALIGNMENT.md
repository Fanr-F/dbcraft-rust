# DBCraft Rust — 执行计划 UI 可视化对齐（参考 `D:\Code\dbcraft`）

| 项目 | 内容 |
|---|---|
| 文档状态 | 设计定稿，按本文生成测试并实现 |
| 参考实现 | `D:\Code\dbcraft`：`src/renderer/src/components/ExplainPlanView.tsx`、`ExplainPlanGraph.tsx`、`src/renderer/src/utils/explain-plan.ts`、`plan-layout.ts`、`plan-svg.ts`、`src/renderer/src/explain.css` |
| 当前实现 | `D:\Code\dbcraft-rust`：`crates/dbcraft-app/src/plan_view.rs`、`crates/dbcraft-app/src/app.rs` |
| 创建日期 | 2026-12-19 |
| 关联文档 | `prd/EXECUTION_PLAN_DESIGN.md`（执行计划入口 / 分句 / 多块堆叠 / 实际计划约束） |
| 读者 | 产品、研发、测试 |

> 本文只处理**执行计划可视化显示**：图形 / 树 / 表格 / 原始视图、节点卡片、搜索与代价过滤、节点详情、摘要、缺失索引、SVG 导出。执行计划入口、取 SQL 规则、多语句拆分、实际计划安全约束沿用 `prd/EXECUTION_PLAN_DESIGN.md`，不在本文重复。

---

## 0. 一句话方案

参考 DBCraft 的执行计划视图语义，把 Rust 端现有的「原始详情文本节点图 + 通用折叠树」调整为：**左到右紧凑节点卡片图、带完整元数据的树行、右侧结构化节点详情面板、可读的计划摘要行、按百分比生效的代价过滤**；保留现有 `egui-snarl` 画布与多语句堆叠计划块，不引入新依赖。

---

## 1. 现状问题清单

逐项对照参考 `ExplainPlanView.tsx` / `ExplainPlanGraph.tsx` / `explain-plan.ts` / `explain.css`：

### 1.1 图形视图（`PlanView::show_body` Graph + `SnarlViewer`）

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| G1 | 节点位置是**从上到下**的层级树（`center_y = 30 + depth * 155`），不是参考的从左到右 tidy tree | 根在左、叶子在右；同父多子纵向排列，父节点垂直居中 | 与执行计划「左流向右」阅读习惯相反，宽树占用巨大高度 |
| G2 | 节点卡片直接显示 `detail` 多行原始文本（操作、logical、rows/cost、object、predicate、seek、output、actual counters 全部堆在一个 Label），行高随属性数量变化 | 固定尺寸卡片：第一行操作符 chip + 操作名 + 并行/警告标记；第二行对象/逻辑操作；第三行代价占比、行数、层级 `Lx` | 节点大小不一、长文本换行、固定垂直间距 155 会与长节点重叠；信息噪音大 |
| G3 | 所有节点带 Snarl 默认折叠按钮（包括叶子），可拖动节点改变位置、可拖拽 Pin 改连线 | 只有存在子节点的节点有折叠按钮；图是只读可视化，不应编辑连线 | 误操作风险；叶子也出现折叠箭头很杂乱 |
| G4 | Pin 为默认蓝色/绿色圆点，节点内容布局为 `sandwich`（Pin 在上下） | 连线从节点左右两侧连接，无可见 Pin 圆点 | 与左到右布局不符，视觉噪点 |
| G5 | `SnarlWidget` 未限制高度，在图块内可能占满整个剩余视口；新建/切换计划后不自动适配视图 | 图形区域固定高度（参考 `min-height: 320px`），首次显示自动 fit 并居中，支持滚轮缩放 / 拖拽平移 / 双击空白适配 | 多个计划块时一屏只能看到一个图；小图也可能被裁在左上角 |
| G6 | 节点边框/背景全部使用默认/硬编码色，选中、搜索命中、警告、并行状态没有独立视觉 | 默认边框、警告琥珀边框、并行蓝色左侧亮条/边框、选中高亮边框、搜索命中高亮、非命中/低代价变暗 | 无法一眼识别问题节点与搜索命中 |
| G7 | 图形节点无折叠子树能力（Snarl 默认折叠只隐藏自身 body） | 点击节点上的 `+/-` 折叠/展开子树；大计划（>1000 节点）默认折叠深度 ≥3 的有子节点 | 大计划一次性铺开，难以聚焦 |

### 1.2 代价过滤与代价占比（`PlanView::apply_search` / `def_matches` / `share`）

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| F1 | **口径错误**：UI 选项是「代价 ≥ 5% / 10% / 25% / 50%」，但过滤用 `def.cost >= min_cost` 和 `node.cost < threshold` 直接拿**绝对子树代价**与百分比阈值比较 | 用节点代价占比 `costPercent`（0–100）与阈值比较 | 绝大多数计划节点代价 < 1，选择任意「代价 ≥ 5%」后所有节点都被隐藏/变暗，过滤功能实际不可用 |
| F2 | `share = 子树代价 / 最大子树代价`，根节点永远是 100%，子节点占比是子树占比；MSSQL 多子节点时同一层占比之和可超过 100% | MSSQL 使用**运算符自身代价**占比（`自身代价 = 本节点子树代价 − 直接子节点子树代价之和`，再除以语句总代价），与 SSMS「成本 %」一致；其他方言按子树代价归一化 | 用户看到 Root = 100%、Join 也接近 100%，无法定位真正最贵算子 |
| F3 | 被 `selected` 的节点没有豁免低代价/搜索变暗 | 选中节点始终高亮，不因低代价/搜索被压暗 | 选中低代价节点后详情可见但图中几乎看不见 |
| F4 | 图形搜索只高亮命中节点，不压暗非命中节点 | 搜索时命中节点高亮，非命中节点变暗（除非 selected / 与选中相关） | 搜索定位不明显 |

### 1.3 树视图（`PlanView::show_tree_node`）

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| T1 | 用通用 `CollapsingHeader`，标题是 `"{id} · {plan_title(detail)}"`，叶子是 `selectable_label` | 每行：缩进 + 展开按钮（仅有子节点）+ 操作名 + 逻辑操作 + 对象 + 代价占比 + 行数 + 并行标记 + 警告 `!` | 看不到对象/代价/行数/警告/并行等关键信息，必须点开详情 |
| T2 | 选中节点只改变文字高亮，没有整行背景/边框；搜索命中只显示「搜索命中」文本 | 选中行 accent 边框 + 浅色底；命中行高亮；警告行琥珀边框；并行节点带「并行」小徽标 | 层级行不清晰，长树中难定位 |
| T3 | 工具栏不显示搜索命中数量 | 图形 / 树模式下搜索框旁显示「N 个匹配」 | 用户不知道搜索是否有结果 |
| T4 | 同样受 F1 的百分比/绝对值口径错误影响 | 按 `costPercent >= threshold` 过滤 | 低代价过滤在树中同样不可用 |

### 1.4 节点详情（`PlanView::show_selected_detail`）

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| D1 | 详情显示在每个计划块体**底部**，用一段 monospace 原始 `detail` 文本 + 一行 `代价 x · 占总代价 y%` | 右侧固定宽度「节点详情」面板（宽度约 320；窄屏收缩）：标题区操作名 + 逻辑操作 + 对象 + 关闭按钮；统计行（行数 / 估算代价 / 占比 / 实际耗时 / 并行执行）；警告徽标；按「标签 - 值」列表显示属性 | 详情淹没在长计划块底部，需要滚动寻找；原始文本可读性差 |
| D2 | 没有「关闭详情」操作 | 面板右上角关闭按钮清除选中 | 无法退出选中态 |
| D3 | 详情内容未区分估算行数与实际行数、未显示警告列表 | 统计区显示实际行数优先于估算行数，警告以徽标显示 | 实际计划的关键指标的辨识度低 |

### 1.5 计划摘要与计划块头

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| S1 | 缺少计划摘要行：没有收集 `StmtSimple` 的语句类型/总代价/估算行数、存储过程名、警告数量、等待统计、并行度等，只把部分 `info` 显示在每块「计划属性 / 等待」折叠区 | 工具栏下方显示摘要行：语句类型、存储过程、总代价、估算行数、警告、执行耗时、执行 CPU、内存授予、内存峰值、等待、并行计划、并行度、并行节点、未并行原因、缺失索引、节点数/计划数 | 用户需要展开折叠区才能看到计划全貌；与参考差距最大的信息层 |
| S2 | 未解析 MSSQL `<Warnings>`（隐式转换、无统计信息、溢出等），节点/摘要无警告数 | 解析 `Warnings` 子项并映射中文标签（无连接谓词 / 统计信息缺失 / 溢出到 tempdb / 隐式转换影响计划 / 索引未匹配 / 等待） | 问题计划无任何提示 |
| S3 | 计划块头没有并行徽标 | 有并行节点或 DOP > 1 时块头显示「并行 / 并行 ×DOP」徽标 | 多块中无法快速识别哪条语句走并行 |

### 1.6 缺失索引区块

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| M1 | 普通折叠头，没有琥珀色提示框；只显示表名、预计提升、完整 SQL；没有列组（EQUALITY / INEQUALITY / INCLUDE） | 琥珀色边框/浅色背景区块；标题「缺失索引建议」+ 提示语；每项：表路径、`影响 XX%` 徽标、复制 SQL 按钮、SQL 代码块、列组行 | 与警告语义不匹配；无法快速看索引键列组成 |
| M2 | 点击复制后的提示返回值被调用方丢弃（`let _ = PlanView::show_missing_indexes(...)`），用户看不到复制反馈 | 复制后显示「已复制缺失索引建议」状态 | 用户不知道是否复制成功 |

### 1.7 表格视图 / 原始视图 / SVG 导出

| # | 现状问题 | 参考行为 | 影响 |
|---|---|---|---|
| B1 | 表格视图同受 F1 过滤口径错误影响；行只高亮第一列文字 | 过滤按占比；选中行保持可辨识；列值简洁（操作/对象/代价/占比/行数/详情） | 表格过滤不可用 |
| B2 | SVG 导出仍是旧的「从上到下」布局，标题为 `nodeId · 整行 detail`，颜色固定旧暗色，节点卡片没有对象/占比/行数 meta，边没有箭头和行数标签 | 参考 `plan-svg.ts`：左到右布局、圆角矩形卡片、操作/对象/meta 三行、警告琥珀边框、曲线边 + 箭头标记 + 行数标签、深色背景 + 强调色 | 导出图与界面图不一致，且不可读 |
| R1 | 原始视图可复制/保存，功能正常；本轮只保留，不重写 | 参考有 1 MB 截断/显示全部；属于既有 PRD 的后续项 | 不在本轮范围 |

---

## 2. 目标视觉与交互

> 以下尺寸是 egui 逻辑像素，参考 DOM/CSS 参数按桌面端比例近似；颜色统一读取 `egui_pop_core::theme::Tokens`，随明暗主题自适应。

### 2.1 图形视图

- **布局**：左到右 tidy tree。
  - 节点外框宽约 `272`（内容宽 `252` + 左右内边距），高度约 `84`；列间距 `68`（列步长 `340`），行间距 `16`（行步长约 `100`）。
  - 根在左；同一父节点的子节点按顺序自上而下排开；父节点垂直居中于子节点范围；可见子树高度参与父级布局；同一节点只布局一次（防环/共享子树）。
  - 折叠节点不布局其子孙；`>1000` 节点的计划初始折叠深度 ≥3 的有子节点。
  - **MSSQL 语句根节点**：单条顶层语句（非 `EXEC` 嵌套批处理）根据 `StmtSimple StatementType` 增加一个语句根节点（`SELECT` / `INSERT` / `UPDATE` / `DELETE` 等），其 operation 为语句类型、rows 取 `StatementEstRows`、cost 取 `StatementSubTreeCost`，运算符自身占比通常为 `0%`，原顶层 `RelOp` 作为其子节点并加深一级；`EXEC` 存储过程保持内部多根结构不再额外包根。`SELECT` 根节点 chip 为 `SQL`。
- **图形容器**：
  - 高度限制在 `340–380`（固定取 `360`），避免单个计划块占满整屏；`SnarlStyle` 背景使用 `tokens.surface.canvas`、`border.default` 边框、圆角 8、网格间距 22。
  - 首次显示自动 fit：按 Snarl 控件的实际屏幕矩形（含 `ui.cursor().min` 偏移）计算缩放与平移，缩放到完整可见（上限 1.0，下限 0.25）并居中；支持 **Ctrl + 滚轮** 缩放、拖拽空白平移、双击空白重新 fit。
  - 滚轮边界：普通滚轮不透传给 Snarl（避免其默认平移与计划块外层滚动条冲突），由外层计划块列表滚动；仅在 `Ctrl + 滚轮` 时缩放图形（egui 独立的 zoom delta），不触发外层滚动。
  - 顶部提示文案：「Ctrl + 滚轮缩放 / 拖拽空白平移；双击空白适配视图；点击节点查看完整属性」。
- **节点卡片**：
  - 顶部行（header）：操作类型 chip（`SCAN` / `SEEK` / `JOIN` / `SORT` / `AGG` / `PAR` / `SPOOL` / `DML` / `OP`，按参考分类配色）+ 操作名（加粗，过长省略，hover 显示完整 detail）+ 并行标记（`并行`）+ 警告 `!`（hover 显示中文警告）+ 折叠按钮（仅有子节点时显示 `−`/`+`）。
  - 主体（body，固定尺寸）：第二行对象（`object`，无则逻辑操作 `logical`，再无需省略，点击卡片选择节点）；第三行 meta：`NN%` 占比（accent 色）、`N 行`（实际行数优先，其次估算）、`L{depth}` 层级（弱化）。
  - 节点边框：默认 `border.default`；有警告 `warning`（1.4px）；并行 `accent` 混合（1.4px）且左侧绘制 3px 竖条；搜索命中 `accent`；选中 `accent` 加粗（2px）且不受变暗影响；变暗节点整体透明度降低（文字/边框颜色向背景混合）。
  - Pin 隐藏仅保留连线端点；禁用拖拽改连线、禁用 Shift 框选编辑效果；节点点击设置选中。
- **交互**：节点不响应拖拽移动位置（布局自动），只响应点击选择/折叠。

### 2.2 计划摘要行与块头

- 工具栏下方显示**首个成功且带摘要的计划**的摘要行（参考 `firstTree.summary`）：
  - 标签弱化、值加粗，横向换行排列；项顺序固定为：
    `语句类型`、`存储过程`、`总代价`、`估算行数`、`警告`、`执行耗时`、`执行 CPU`、`内存授予`、`内存峰值`、`等待`、`并行计划`、`并行度`、`并行节点`、`未并行原因`、`缺失索引`、`节点数`（多根时 `计划数`）。
  - 内存 KB 格式化为 KB / MB / GB；等待最多列 3 项，超出显示「等 N 项」。
  - MySQL JSON/ANALYZE：显示 `查询代价` / `计划类型`、`节点数` 等可用摘要；SQLite 显示 `节点数`。
- 计划块头：成功块若计划 `parallel` 为真，紧跟状态徽标显示「并行」或「并行 ×DOP」徽标（accent/info 色）。警告数量在摘要行体现，不重复塞满块头。

### 2.3 树视图

- 每行（缩进 `depth * 16`）：
  - 有子节点：`▾` / `▸` 展开按钮（点击切换，默认展开；`egui` 自定义状态，不依赖通用 CollapsingHeader）；叶子留等宽空位。
  - 操作名（加粗、可点击选中）；并行节点显示「并行」小徽标；有逻辑操作时显示弱化文字；对象显示 monospace 弱化文字（过长截断，hover 显示完整）；
  - 右侧：占比（accent 色，`NN%`，无则省略）、行数（`N 行`，实际行数优先，无则省略）、警告 `!`（警告色，hover 列出中文警告）。
- 行容器：选中行 accent 边框 + accent 浅底色；搜索命中行 accent 浅底色；有警告且未选中行使用 warning 淡边框；hover 有浅背景反馈。
- 过滤语义保留现有约定：搜索命中节点及其祖先可见，非命中分支隐藏；低代价节点隐藏；当前选中节点豁免低代价/搜索过滤以便详情可见。
- 搜索框非空时，工具栏旁显示 `N 个匹配`（所有成功块累计子串命中数，大小写不敏感，匹配范围包含 detail 中的操作/对象/属性/警告）。

### 2.4 节点详情右侧面板

- 计划块区域改为左右分栏：左侧计划块滚动列表；存在选中节点时右侧固定宽 `320` 的「节点详情」面板（圆角卡片 + 左边框/间距），高度与计划块列表一致并独立滚动；无选中节点时计划块占满全宽。
- 面板内容：
  - 顶栏：标题「节点详情」+ 关闭按钮（关闭即清除所有块的选中状态）。
  - 头信息：操作名加粗；逻辑操作弱化；对象 monospace 可换行。
  - 统计块（横向换行）：`行数`（实际优先或估算，格式化 1,234 / 12.3K / 1.2M）、`估算代价`（6 位小数）、`占比`（整数百分比）、`实际耗时`（ms）、`并行执行 是`。
  - 警告徽标行：每个警告一个 warning 色小徽标。
  - 属性列表：按「标签 / 值」纵向排列，标签弱化小字，值可选中可换行；从 `detail` 解析：
    - 估算统计：`估算行数`、`估算代价`、`估算 CPU`、`估算 I/O`
    - 实际统计：`实际行数`、`实际读取行数`、`实际耗时`、`实际 CPU`、`实际执行次数`、`实际逻辑读`、`实际物理读`
    - 对象：`对象`（schema.table.index 形式，若存在）
    - 谓词/寻址/输出：`谓词`、`Seek 条件`、`输出列`
    - 其他 detail 行按 `键: 值` 保留，无冒号归入 `说明`
- 多个块之间同一时间只保留一个选中节点：点击任意块中的节点后，清除其他块的选中状态。再次点击其他节点替换选择；关闭按钮或切换块后清理（新计划生成时清空）。

### 2.5 缺失索引区块

- 使用 warning 着色边框/浅背景圆角框包裹，位于摘要行之后、计划块之前。
- 内部保留可折叠头「缺失索引建议 (N)」，默认展开；旁附提示：「来自 SQL Server MissingIndexes，请在测试环境评估后再执行」。
- 每项：表全名 `db.schema.table`（加粗 monospace）、`影响 XX.X%` warning 徽标、`复制 SQL` 小按钮、SQL 代码块（monospace 可选中换行）、列组行：`EQUALITY: a, b` / `INEQUALITY: c` / `INCLUDE: d`（空组省略）。
- 点击复制后在区块头部显示「已复制缺失索引建议」状态（下次点击/新计划清理）。

### 2.6 表格视图与 SVG

- 表格视图：
  - 过滤继续使用搜索 + 占比阈值（修复为 `cost_percent`）；
  - 列保持「节点 / 父 / 代价 / 占比 / 详情」，节点列显示操作名（选中态清晰），占比列使用修复后的运算符占比；
  - 行选中同步到右侧节点详情面板。
- SVG 导出（`PlanView::to_svg`）：
  - 使用与图形视图相同的左到右 tidy 布局（节点 224×76、列间距 56、行间距 18、四周 padding 24，或与当前常量一致）；
  - 深色配色：背景 `#0b1120`、节点 `#0f172a`、边框 `#334155`、警告边框 `#fbbf24`、文字 `#e2e8f0`、弱化 `#94a3b8`、强调 `#38bdf8`、边 `#475569`；
  - 卡片三行：操作名（截断 26 字）、对象/逻辑操作（截断 34 字）、meta（占比 / 行数 / 并行，用 ` · ` 连接）；
  - 边：三次贝塞尔曲线 + 箭头 marker + 子节点行数标签（如有）；XML 特殊字符正确转义。

### 2.7 原始视图与主题

- 原始视图保持现有「复制原始计划 / 保存原始计划…」与 monospace 文本展示；保存扩展名仍按格式（`.sqlplan` / `.json` / `.txt`）。
- 所有新增绘制读取 `Tokens::of(ctx)`；明暗主题下背景、文字、边框、warning/accent 均取自 theme tokens（SVG 导出固定深色主题，与参考 `buildExplainPlanSvg(..., 'dark')` 对应）。

---

## 3. 实现要点（Rust）

### 3.1 `plan_view.rs` 数据模型

- `PlanDef` 增加结构化字段（在 `from_defs` 前从最终 `detail` 刷新）：
  - `operation`（首行，MySQL ANALYZE 去掉 `(cost=...)` 指标后缀）
  - `logical_operation`（`logical: ...`）
  - `object`（`object: ...`；`· index: X` 规范化显示为 `.X`；MySQL `object: 表名`）
  - `estimated_rows` / `actual_rows` / `actual_time_ms`（解析 `rows:`、`rows=`、`actual rows:`、`actual time:`）
  - `cost`、`cost_percent`、`parallel`（`parallel` token）、`warnings`（MSSQL `<Warnings>` 子元素/属性映射中文）
  - `depth`、`child_count`（`from_defs` 遍历填充）
- 代价占比：
  - `MSSQL`：每根子树独立计算；节点自身代价 = `max(0, 子树代价 − ∑直接子节点子树代价)`；`cost_percent = 自身代价 / 根子树代价 * 100`，clamp 0..100；
  - `MySQL/SQLite`：`cost_percent = 本节点代价 / 根代价 * 100`；
  - `PlanNode` 存 `cost_percent`，过滤/绘制统一使用。
- `PlanView` 增加：
  - `summary: Vec<(String, String)>`、`parallel: bool`、`degree_of_parallelism: Option<u32>`、`warnings_count: usize`
  - `collapsed_nodes: HashSet<i64>`（图形节点折叠）、`tree_collapsed: HashSet<i64>`（树行折叠）、`needs_fit: bool`
  - 公开 getter：`summary_items()`、`parallel()`、`degree_of_parallelism()`、`warnings_count()`、`search_match_count(&self, query)`、`selected_node_detail() -> Option<PlanNodeDetail>`、`clear_selection()`
- MSSQL 解析新增：
  - 扫描 `StmtSimple` 的 `StatementType` / `StatementSubTreeCost` / `StatementEstRows`；`StoredProc` 的 `ProcName`；`QueryPlan` 的 `DegreeOfParallelism` / `NonParallelPlanReason`；`MemoryGrantInfo`、`QueryTimeStats`、`WaitStats`（已有，转为结构化摘要值）。
  - 跟踪 `StmtSimple` 嵌套深度与顶层数量：仅当 `top_stmt_count == 1 && !has_nested_stmt` 且 `StatementType` 非 `EXEC*` 时插入语句根节点（`mssql_statement_root_operation`），将原顶层 `RelOp` 的 `parent` 指向该根；`StatementType=SELECT` 的 `detail` 带 `rows` / `cost` 统计行，解析后 `cost_percent = 0%`。
  - 扫描 `Warnings` 块，维护 `warning_target` 指向当前 `RelOp`；支持子元素名称与 `Warnings` 标签属性；按参考映射表转中文并去重。
  - `StatementText` / 对象文本 XML 实体解码保持上一轮实现。
- 图形 tidy 布局抽成纯函数：
  ```rust
  fn layout_graph_slots(
      defs: &[PlanDef],
      roots: &[i64],
      children: &HashMap<i64, Vec<i64>>,
      collapsed: &HashSet<i64>,
  ) -> HashMap<i64, GraphSlot> // { pos: Pos2, depth: usize }
  ```
  使用 visited 去重防环；折叠节点不展开子节点；根/兄弟按总高度堆叠并居中。
- 图形渲染：
  - `SnarlStyle`：`node_layout` 默认 `Coil`（左右 Pin+ body），`pin_size = 0`，自定义 `PlanPin` 实现 `SnarlPin` 只提供连线颜色不绘制 Pin；`collapsible = false`；隐藏 Snarl 默认选择框；`bg_frame`/`bg_pattern`/`wire_width` 使用主题与参考风格；max/min scale 0.25/2.0。
  - `PlanViewer` 持有 `Tokens`、待处理折叠节点、fit 变换；`node_frame` 按节点状态给出填充/边框/圆角；`show_header` 绘制 chip/操作名/并行/警告/折叠按钮；`show_body` 用固定尺寸画布绘制对象行与 meta 行，`interact` 点击选择；禁用 connect/disconnect/drop。
  - 滚轮隔离：调用 `SnarlWidget::show` 前暂存并把 `InputState.smooth_scroll_delta` 置零，返回后恢复；Snarl 不再用普通滚轮平移图形，外层 `ScrollArea` 正常滚动。`Ctrl + 滚轮` 在 egui InputState 中已转为 `zoom_factor_delta`（`zoom_delta()`），不受清零影响，继续缩放图形。
  - 重建 snarl：折叠切换后按新可见集合重建节点与连线，保留选中/搜索状态并重新 fit。
- 树行渲染使用 `PlanDef` 结构化字段与自定义展开状态；块头/摘要/详情/缺失索引由 `app.rs` 根据公开 getter 渲染。
- SVG 导出重写为左到右布局 + 参考高对比暗色配色；测试断言箭头、meta、转义。

### 3.2 `app.rs` 渲染

- `QueryTab` 增加 `plan_index_notice: Option<String>`（缺失索引复制状态），新建/清空/生成计划时重置。
- `render_plan_inline`：
  1. 全局工具栏（视图切换 / 搜索 / 命中数 / 代价阈值 / 实际或估计徽标 / 摘要计数）；
  2. 请求级错误；
  3. 摘要行（首个成功块 summary）；
  4. 缺失索引琥珀框（调用 `PlanView::show_missing_indexes(ui, &indexes, &mut tab.plan_index_notice)`）；
  5. 左右分栏：左侧计划块 ScrollArea（块头含并行徽标 + 状态 + 耗时 + SQL 预览 + 导出 SVG；块体错误或 `plan.show_block`），右侧节点详情面板（由 `selected_node_detail()` 构建，关闭按钮清空所有块选中）。点击节点切换到另一块时清理其他块选中。
- 测试辅助：
  - 复用 `painted_texts` 收集 painter 文本；新增 `frame_painted_texts(&FullOutput)`；
  - 摘要/树/详情/缺失索引/无 ID 冲突渲染测试。

---

## 4. 测试清单（按本文生成）

### 4.1 `crates/dbcraft-app/src/plan_view.rs`

| 用例 | 断言 |
|---|---|
| `mssql_cost_percent_uses_operator_own_cost` | 根子树 1.0、两个子节点 0.4/0.2 → 根自身 0.4（40%）、子 40%/20%；合计 100%；MySQL JSON/SQLite 仍按子树代价归一化 |
| `cost_threshold_filters_by_percent_not_absolute_cost` | 设 `min_cost = 25.0`：占比 20% 的节点在树中隐藏、图中 dimmed；40% 节点保留；选中节点不被隐藏/变暗；修复旧「绝对代价 < 5 全部消失」问题 |
| `extracts_structured_node_fields_and_detail_panel` | MSSQL XML 含 LogicalOp、Object/Index、EstimateRows、actual counters、Parallel、Warnings → 结构化字段正确；`selected_node_detail()` 返回操作/逻辑/对象/行数/代价占比/实际耗时/并行/中文警告及标签值字段；`clear_selection` 生效 |
| `mssql_plan_summary_includes_statement_parallel_memory_waits_and_indexes` | 含 StmtSimple 属性（自动生成 SELECT 根）、DOP=4、MemoryGrant、QueryTimeStats、Wait、Warnings、MissingIndex → `summary_items()` 按序包含 `语句类型 SELECT`、`总代价`、`估算行数`、`警告 1`、`执行耗时 8 ms`、`执行 CPU 3 ms`、`内存授予 2.0 MB`、`内存峰值 1.0 MB`、`等待 ...`、`并行计划 是`、`并行度 4`、`并行节点 1`、`缺失索引 1`、`节点数 3`；`parallel()` 为真 |
| `adds_select_statement_root_for_mssql_select` | `StatementType="SELECT"` 的单语句 Showplan → 2 个节点：`SELECT` 根（parent 0、depth 0、rows 10、cost 0.01、cost_percent 0%、chip `SQL`）+ `Table Scan` 子节点（parent 根、depth 1、100%）；摘要含 `语句类型 SELECT` / `节点数 2`；布局根在子左侧；根节点详情含估算行数/代价 |
| `fit_graph_transform_centers_bounds_in_viewport_rect` | `fit_graph_transform` 使用带屏幕原点的 `viewport Rect`：小计划居中且 scale=1，宽计划按比例缩小并仍居中于 viewport 中心（修复自动 fit 忽略 `ui.cursor().min` 导致节点画到视口外） |
| `graph_layout_places_root_left_of_children_and_centers_parent` | `layout_graph_slots` 根 x < 子 x；兄弟 y 不重叠；父 y 位于子节点范围中心；折叠根后仅根有 slot；共享/成环不递归死循环 |
| `graph_auto_collapses_deep_nodes_for_large_plans` | 构造 >1000 节点计划 → 初始 `collapsed_nodes` 包含深度 ≥3 且 `child_count > 0` 的节点，浅层/叶子不在其中；`toggle_graph_node_collapse` 可切换并反映到可见布局 |
| `search_match_count_counts_matches_across_details` | 对操作/对象/属性/警告大小写不敏感计数；空查询返回 0 |
| `exports_left_to_right_svg_with_arrows_rows_and_warning_border` | `to_svg()` 输出含 `<marker`、`marker-end`、左到右节点坐标（根 x < 子 x）、对象行、占比/行数 meta、警告边框色 `#fbbf24`、边行数标签；XML 特殊字符转义保持 |
| `missing_index_exposes_equality_inequality_include_groups` | `column_groups_text()` 输出 `EQUALITY: ... · INEQUALITY: ... · INCLUDE: ...`（空组省略）；`to_svg`/解析缺失索引既有测试保持 |
| `sums_mssql_actual_rows_across_parallel_threads` | 两个 `RunTimeCountersPerThread`（ActualRows 3 / 4，Elapsedms 2 / 5）→ 节点 `actual_rows = 7`、`actual_time_ms = 5`，实际行数合计而不是只取最后线程 |

### 4.2 `crates/dbcraft-app/src/app.rs`

| 用例 | 断言 |
|---|---|
| `renders_plan_summary_parallel_badge_search_count_and_missing_indexes` | 注入含并行/警告/缺失索引的 MSSQL 计划块，渲染 `render_plan_inline`：绘制文本含 `总代价`、`并行计划`、`并行 ×4`、`警告`、`缺失索引建议`、`影响`、`EQUALITY: user_id`、`INCLUDE: total`；设置搜索后出现 `1 个匹配`；图形/树/原始/表格入口存在且无 egui ID 冲突 |
| `renders_tree_rows_with_logical_object_cost_rows_and_warning_badge` | 树模式下绘制文本包含操作名、逻辑操作（如 `Inner Join`）、对象（`dbo.users.PK_users`）、`40%`、`5 行`、警告徽标 `!`；选中节点行高亮可见（accesskit/paint 不崩溃） |
| `renders_selected_node_detail_panel_with_structured_fields` | 设置选中节点后渲染：绘制/accesskit 文本包含 `节点详情`、操作名、`行数`、`估算代价`、`占比`、`实际耗时`、`并行执行`、警告标签、`实际行数` 等字段标签；关闭按钮存在；无 ID 冲突 |
| `renders_graph_nodes_with_compact_cards_and_bounded_height` | 多节点图渲染两帧：绘制文本包含 SELECT 根（`SELECT` / `SQL` / `0%` / `10 行` / `L0`）与各子节点操作/对象/meta（如 `40%`、`5 行`、`L1`/`L2`），不包含整段多行 detail 的换行堆叠；节点文本位于图形提示文案下方且落在受限视口内（自动 fit 屏幕坐标正确）；无 egui ID 冲突 |
| `plain_wheel_over_graph_scrolls_plan_list_without_panning_graph` | 指针位于图形视口内发送普通滚轮 `MouseWheel`：外层计划块列表滚动（提示文案 y 变化），图形节点相对提示的位置保持不变（Snarl 未被平移）；`Ctrl + 滚轮` 时节点间距随缩放变化且外层不滚动 |
| `stacked_plan_blocks_render_without_egui_id_clashes`（既有） | 保持：4 种视图 × 2 个成功块 + 1 失败块连续两帧无 ID 冲突 |
| `builds_and_renders_stacked_plan_blocks_in_app`（既有） | 保持并补充：摘要/并行/视图入口正常 |
| 既有执行计划测试 | 入口、选区、分句、实际计划只读约束、多语句拆分、XML 实体解码、原 plan_view 解析测试全部保持通过（SVG 文本断言按新格式更新） |

---

## 5. 验收标准

1. 图形视图从左到右排列，节点为统一尺寸紧凑卡片（操作 chip + 操作名 + 并行/警告 + 对象/逻辑 + 占比/行数/层级），无节点重叠、无多行详情撑高节点；MSSQL 单条 SELECT 等语句带有 `SELECT` 语句根节点；首次进入无需双击即自动适配并居中图形，图形区域高度受控。
2. 「代价 ≥ 5/10/25/50%」按节点**占比**生效：MSSQL 占比使用运算符自身代价，根 100% 不再掩盖子节点；被选中节点不因过滤/搜索变暗或隐藏。
3. 树视图每行显示操作、逻辑、对象、占比、行数、并行与警告标记；选中/命中/警告有独立视觉；搜索显示 `N 个匹配`。
4. 选中节点后右侧出现「节点详情」面板，展示标题、统计、警告徽标与结构化属性；关闭按钮清除选中；多块之间只有一个选中节点（实际渲染循环会清理其他块的选中状态）。
5. 工具栏下方显示计划摘要行（语句类型/代价/行数/警告/耗时/CPU/内存/等待/并行/节点数等可用项）；计划块头显示并行徽标。
6. 缺失索引区块为 warning 风格提示框，包含列组信息与复制反馈。
7. SVG 导出为左到右卡片图，含箭头与行数标签，保持 XML 转义。
8. `cargo test -p dbcraft-app` 与 `cargo test --workspace` 全部通过；`stacked_plan_blocks_render_without_egui_id_clashes` 等渲染测试无 egui ID 冲突。

---

## 6. 非目标 / 后续项

- 不替换 `egui-snarl` 为自绘 DOM 风格画布；不实现参考的节点拖拽自由布局、边逐条行数/粗细动态样式（保留 Snarl 连线与自适应配色）。
- 不实现 `PlanCompareView` 独立对比页、异步取消/超时、查询历史「查看执行计划」、MariaDB（沿用 `prd/EXECUTION_PLAN_DESIGN.md` 的既有边界）。
- 原始视图 1 MB 截断/显示全部仍按既有 PRD 留待后续。
- 节点详情属性列表只展示当前 `PlanDef` 已解析的字段；Showplan 中尚未解析的更多属性（如 Hash 键、排序、存储引擎等）后续扩充解析模型时自动进入列表。
