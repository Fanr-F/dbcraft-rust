# 左侧连接 / 对象树功能差异清单（参考项目 vs Rust 版）

| 项目 | 内容 |
|---|---|
| 文档状态 | 已按当前源码逐项盘点；2026-12-16 完成一轮对齐实现，详见 §13 |
| 对照参考 | `D:\code\dbcraft`（Electron + React + TypeScript） |
| 当前实现 | `D:\code\dbcraft-rust`（eframe / egui 0.37，主代码集中在 `crates/dbcraft-app/src/app.rs`） |
| 对照范围 | 左侧栏：连接头部 / 搜索 / 连接列表 / 分组 / 连接展开 / 数据库与对象树 / 表子对象 / SQL Server Agent 节点 / 右键菜单 / 加载刷新 / 持久化 / 相关视觉细节 |
| 更新日期 | 2026-12-16 |
| 图例 | ✅ 已对齐 · 🟡 部分对齐（有可见或行为差异） · ⬜ 未实现 / 缺失 · ➕ Rust 版独有 |

> 说明：本文只覆盖左侧树及其直接联动的交互（建查询、打开表数据、查看 DDL、对象搜索入口、Agent、连接配置导入导出等），不重复已有文档中的标签栏、编辑器、结果区、弹窗整体布局差异。参考项目的一级依据是 `Sidebar.tsx`、`ObjectTree.tsx`、`utils/groups.ts`、`App.tsx` 中 `browseViews` 及相关处理函数；Rust 版依据是 `show_object_tree`、`show_connection_entry`、`show_connection_header`、`show_table_group`、`show_routine_groups` 以及 `metadata.rs`。

## 0. 对照源码入口

### 0.1 参考项目

| 文件 | 位置 / 规模 | 负责内容 |
|---|---|---|
| `src/renderer/src/components/Sidebar.tsx` | 1~1580 行 | 侧栏头部、连接搜索、分组（`A/B/C` 多级）、连接行、连接展开/收起、连接与分组右键菜单、导入导出菜单、Agent 树节点、所有回调透传 |
| `src/renderer/src/components/ObjectTree.tsx` | 1~977 行 | 数据库层、表/视图/存储过程文件夹、MSSQL schema 分组、表子对象（约束/触发器/索引）懒加载、键盘导航、200 条分页、树内右键菜单 |
| `src/renderer/src/utils/groups.ts` | 1~59 行 | `buildGroupTree`：按 `/` 构建多级分组，组名/连接名按 `zh-CN` 排序，`countGroup` 统计含子组数量 |
| `src/renderer/src/App.tsx` | `browseViews` 1299~1328、`openBrowseConnection` 1852~1862、`refreshBrowse*` 1864~1915、`openTableFromBrowse` 1941~1969、`openObjectDefinitionFromBrowse` 1975~2017、`openTableDataFromBrowse` 2065~2122、`openObjectSearch` 2126~、`connectionStates` 1122~1162、`newQueryForConnection` 4872、分组重命名/删除/移动 4876~4950、`loadAgentJobs` 5599~ 等 | browse 会话生命周期、对象打开动作、刷新、对象搜索、Agent |
| `src/shared/ipc-contract.ts` | `SchemaObject` 358、`DatabaseInfo` 410、`TableExtras` 454、`TableIndexInfo` 591、`DATABASE_TYPE_LABELS` / `ENVIRONMENT_LABELS` 1216~1245 | 树所用数据模型与方言/环境标签 |

### 0.2 Rust 版

| 文件 / 位置 | 负责内容 |
|---|---|
| `crates/dbcraft-app/src/app.rs` 665~717 | `TreeAction` 枚举 |
| `app.rs` 6163~6552 | `show_object_tree`：侧栏头部、新建菜单、导入导出、搜索框、连接分组排序、ScrollArea、`TreeAction` 分发 |
| `app.rs` 20938~20957 | `group_connections`：单层分组构建与排序 |
| `app.rs` 21404~21429 | `collapsing_is_open` / `record_collapsing_click`：展开状态读写 |
| `app.rs` 21469~21589 | `show_connection_header`：连接卡片绘制 |
| `app.rs` 21591~22047 | `show_connection_entry`：连接展开体、系统对象开关、数据库/schema/表/视图/存储过程/函数渲染、连接右键菜单 |
| `app.rs` 22060~22451 | `show_table_group`：表/视图文件夹 + 表内列/索引/外键/CHECK/触发器 |
| `app.rs` 22453~22554 | `show_routine_groups`：存储过程 / 函数分组 |
| `app.rs` 2236~2381 | `create_tab`：建标签、首次加载服务器元数据、`mark_used` |
| `app.rs` 2383~2451 | `open_table`：双击表打开表数据页 |
| `app.rs` 4690~4744 | `refresh_metadata` / `refresh_metadata_with_system` |
| `app.rs` 10366~10392 | `refresh_all_metadata` / `refresh_all_objects` |
| `app.rs` 12750~14098 | 对象搜索模态窗 |
| `crates/dbcraft-app/src/metadata.rs` 188~260、315~、418~、884~ | `Metadata` 模型与 SQLite / MySQL / MSSQL 同步加载 |
| `crates/dbcraft-storage/src/connections.rs` 51、119~123 | `ConnectionProfile.last_used`、`mark_used` |

---

## 1. 整体架构差异（决定后续所有细节差异）

| 维度 | 参考项目 | Rust 当前实现 | 影响 | 状态 |
|---|---|---|---|---|
| 树的数据来源 | 每个连接有独立的 browse 会话（`browse-<connectionId>`），`browseViews` 里保存该连接的 `status / message / databases / objectsByDatabase / tableExtras / showSystemObjects / schemaLoading` 等 | 无 browse 会话；树直接读取 `self.metadata: HashMap<u64, Metadata>`（单连接一份全局快照） | 参考可以按连接异步连接、逐库/逐表懒加载、显示连接状态；Rust 只能整连接一次性同步加载元数据 | 🟡 |
| 元数据加载时机 | 展开连接时 `openBrowseConnection` 建立 browse 会话并异步加载数据库与当前库对象；搜索/展开其他库/展开表时按需加载；展开已有库时还会刷新 | ① 启动时只加载所有 SQLite 的元数据（`load_all_metadata`，app.rs:1723）；② MySQL/MSSQL 元数据只在创建标签（`create_tab`）或手动刷新时同步连接数据库加载；③ `create_tab` 里一次性遍历全部数据库执行 `USE` + 加载表/视图/存储过程（metadata.rs:884~984） | 新建服务器连接后不打开标签时，展开连接看不到对象树；展开动作本身不触发加载；大库刷新会阻塞 UI | ⬜ |
| 连接展开状态 | `expandedConnections` 为组件本地 state，默认全部收起；点击展开才建立 browse 会话；同一时间可保留多个已展开连接（会话不关闭） | 连接默认展开（`collapsing_is_open(..., true)`），状态持久化在 `settings.collapsed_tree_nodes` | 首次进入时 Rust 所有连接都展开且服务器连接多显示占位文案；参考默认收起 | 🟡 |
| 展开子节点持久化 | 按连接维度存 `localStorage['dbcraft.tree-expanded.v1']`；连接内节点键为 `db:...`、`tables:...`、`schema:...`、`extras:...` 等；`extras:/constraints:/triggers:/indexes:` 不跨重启 | 扁平列表 `settings.collapsed_tree_nodes`，带 `+`/`-` 前缀；只对连接、分组、数据库（`database:<id>:<db>`）、schema（`schema:<id>:<db>:<schema>`）写入；表/视图文件夹、表行、列、子对象折叠依赖 egui 自身内存与 `DBCRAFT_EXPAND_TABLES` / `DBCRAFT_EXPAND_ROUTINES` 环境变量默认值 | 重启恢复粒度不同 | 🟡 |
| 状态模型 | 连接点：`idle / opening / ready / error`，展示“未连接 / 连接中 / 已连接 / 连接失败”及失败原因；数据库有 `state / accessible / mirroring`；加载有 `schemaLoading`、`databaseLoading`、`tableExtrasLoadingKey` | 连接点：无元数据=灰点，元数据无错=绿点，`metadata.error` 有值=红点；无“连接中”态；数据库只有 `Vec<String>` + `database_status: HashMap<String,String>`；无按库/按表 loading 态 | 树内状态反馈差距大 | 🟡 |

---

## 2. 侧边栏外壳（头部 / 空态 / 搜索）

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-01 | 侧栏标题 | `连接`（`sidebar-heading`） | `连接`（10px 强文本） | ✅ |
| SB-02 | 右上角「新建连接」 | 单一图标按钮，直接打开新建连接弹窗（默认类型 MySQL，支持 5 种方言卡片，见既有弹窗差异文档） | 打开 `egui::Popup::menu`，里面是 `SQLite 数据库…` / `MySQL 连接…` / `MSSQL 连接…` 三项；无 Percona/MariaDB | 🟡 |
| SB-03 | 右上角「导入 / 导出连接配置」 | 图标按钮弹出根菜单：① `导出连接配置…`（无连接时禁用，点击后在第二级列出每个连接 `分组 / 名称` 或 `名称`，选择后导出该连接）② `导出全部连接`（无连接时禁用）③ `导入连接…` | 图标按钮直接弹出两个菜单项：`导出连接配置…`（固定导出全部连接为 JSON）和 `导入连接配置…`；无单连接导出、无禁用态 | 🟡 |
| SB-04 | 无连接空态 | 搜索框和树都不渲染，显示插头图标 + `还没有连接` + `新建第一个连接` 按钮（点击打开新建连接） | 不渲染空态；仍显示搜索框与空白树区域 | ⬜ |
| SB-05 | 搜索框占位文案 | `搜索连接 / 表 / 视图 / 作业…（Enter 搜定义）` | `搜索连接 / 表 / 视图…（Enter 搜定义）`（缺少“作业”） | 🟡 |
| SB-06 | 搜索过滤字段 | 连接名、分组、方言标签、SQLite 文件路径或服务器 host/port/database；另外：若搜索命中**当前活动连接**的数据库名 / 对象名 / Agent 作业名，保留该连接；若命中任一已建立 browse 视图中的数据库/对象名，保留对应连接 | 只过滤连接自身字段：`profile.name`、`profile.target`、`profile.kind.label()`、`profile.group`；不匹配 `profile.database`、不匹配任何数据库名/对象名/作业名 | ⬜ |
| SB-07 | 搜索对树内容的过滤 | 关键字传给 `ObjectTree`：① 表/视图/存储过程文件夹内部按 `object.name` 过滤；② 文件夹计数显示的是过滤后的数量；③ 搜索时所有数据库节点都显示，MSSQL schema 默认展开、数据库默认展开（默认展开值变为 true，用户曾显式折叠的节点仍尊重已存状态）；④ 展开状态下未加载缓存的其他库会自动触发按需加载（`useEffect` on `normalizedQuery`） | 只影响侧栏连接列表；已展开连接内部的数据库、表、视图、存储过程、函数完全不按关键字过滤，也不会自动展开/加载未缓存库 | ⬜ |
| SB-08 | 搜索无结果文案 | `没有匹配的连接或对象`（紧凑空态） | `没有匹配的连接`（仅当连接列表为空且关键字非空时） | 🟡 |
| SB-09 | 搜索框 Enter | 需要存在活动连接（`activeConnectionId`）；将当前关键字传给 `onOpenObjectSearch(activeConnectionId, treeQuery.trim())`，打开/复用“对象搜索”页签并预填 query，若已有搜索在跑会先取消；若没有活动连接则直接忽略 | 只要关键字非空就 `TreeAction::OpenObjectSearch(query)`，打开对象搜索**模态窗**；未要求活动连接，模态窗内若 `object_search_profile()` 找不到连接则显示“请先打开一个数据库连接”（`object_search_profile` 会优先活动标签连接，否则回退到连接列表第一个） | 🟡 |
| SB-10 | 搜索框 Esc | 无 Esc 清空逻辑 | 焦点在搜索框且按 Esc 时清空 `connection_search` | ➕ |
| SB-11 | 分组折叠与搜索 | 有搜索关键字时忽略 `collapsedGroups`（分组强制展开显示） | 不受搜索影响 | 🟡 |
| SB-12 | 树的滚动容器 | `.sidebar-tree-scroll`：`flex:1; min-height:0; padding:6px; overflow:auto` | `egui::ScrollArea::vertical().id_salt("sidebar-tree-scroll").auto_shrink([false,false])` | ✅（功能等价） |

---

## 3. 连接列表与分组

### 3.1 排序（含双击连接跳顶问题）

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-20 | 连接排序 | `buildGroupTree` 内对同一分组的连接按 `input.name` 使用 `localeCompare(right, 'zh-CN')` 排序；组名同样按 `zh-CN` 排序；顺序稳定，不随打开/使用变化 | 先按 `last_used` 降序、同值再按 `id` 升序（app.rs:6293~6298）；而 `create_tab` 每次都会 `connections.mark_used(connection_id, now_millis())`（app.rs:2293） | ⬜（行为不一致） |
| SB-21 | 双击连接时列表保持不动 | 双击连接只新建查询，不会改写排序字段，行位置不变 | 双击连接 → `TreeAction::NewTab` → `create_tab` → `mark_used` 更新时间戳 → 排序把它移到最前（若不再置顶则上移），表现为“双击后该连接跳到最上面/树顶”，同时可能引起滚动位置跳动 | 🟡（Bug 级差异） |

> 备注：用户已单独反馈“双击左侧树连接会跳到最上面，不要跳”。根因即上表 SB-20/SB-21：树按 `last_used` 排序且双击打开的建标签流程会刷新 `last_used`。参考项目没有按最近使用排序，而是按名称稳定排序。

### 3.2 分组模型

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-22 | 分组路径 | 按 `/` 拆分构建多级分组树（如 `工作/报表` 形成“工作 → 报表”嵌套）；路径片段会 `trim`，空片段忽略 | 把 `profile.group` 整串当单个分组名，不按 `/` 拆分；输入 `A/B` 会显示成一个名为 `A/B` 的扁平组 | ⬜ |
| SB-23 | 组内连接排序 | 按连接名 `zh-CN` 排序 | 按 `last_used` 降序 + `id` | 🟡 |
| SB-24 | 组计数 | 组头右侧 `.tree-count` 显示 `countGroup(node)`（含所有子组连接数） | 组头文案 `name (count)`，仅当前层 `members.len()`，不支持子组 | 🟡 |
| SB-25 | 存在分组时的「未分组」头 | 只要存在任意分组（`hasGroups`），先渲染 `未分组` 组头（带折叠箭头与连接计数），未分组连接放在它下面；再渲染顶层命名分组；无任何分组时连接平铺、不显示“未分组”头 | 没有“未分组”组头；`group_connections` 把 `Some(group)` 组排在前面、`None` 未分组连接直接平铺在最后 | 🟡 |
| SB-26 | 分组顺序 | 同层组名按 `zh-CN`；未分组固定在最前 | 命名组按小写字母序，未分组固定最后 | 🟡 |
| SB-27 | 分组折叠状态 | 组件本地 `collapsedGroups`，默认全部展开；重启不保留 | `settings.collapsed_tree_nodes` 中的 `-group:<name>` / `+group:<name>`，跨重启保留 | 🟡 |
| SB-28 | 分组右键菜单 | 组头右键：`重命名分组`（变为行内输入框，Enter 提交 / Esc 取消 / blur 取消；改名不能含 `/`，否则 `alert` 提示；改名会同步更新该组及其所有子组下所有连接的 `group` 字段）、`删除分组`（`confirm` 提示：组内连接移到未分组，连接本身不删；同步清空这些连接的 `group`） | 无分组右键菜单；分组重命名/删除只能到连接右键 `分组…` 打开 `GroupDraft` 弹窗修改单个连接的 `group`；不支持批量改子组、无删除分组概念 | ⬜ |
| SB-29 | 分组拖放 | 连接行 `draggable`，`dataTransfer` 携带连接 id；连接行和分组头（含“未分组”头）都可 `onDrop`，把该连接移动/移出分组；组头不接受分组自身嵌套拖拽 | egui 原生 drag payload：连接头 `dnd_set_drag_payload(profile.id)`；释放到连接头 → `MoveToGroup(id, 目标连接所在组)`；释放到命名分组组头 → `MoveToGroup(id, Some(name))`；可以拖到同组连接完成组内移动，但没有“未分组”放置区，无法通过拖拽移出分组（只能右键/分组弹窗修改） | 🟡 |
| SB-30 | 组头键盘可达 | 组头 `role="button" tabIndex=0`，支持 Enter / Space 折叠/展开 | egui `CollapsingHeader` 默认可点；无专门键盘语义约定 | 🟡 |

### 3.3 连接行展示

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-31 | 展开控件 | 左侧独立 18px `connection-expand` 按钮（带箭头、aria-label/title“展开/收起 X 的对象”），与行主体分离 | 整张卡片（42px 高）即热区，箭头画在卡片左侧，无独立展开按钮 | 🟡 |
| SB-32 | 方言标识 | 8px 圆点 `.db-dot.db-<dialect>`，按 SQLite 蓝 / MySQL 系橙 / MSSQL 紫着色 | 卡片左侧 3px 竖条 `bar`，使用 `dialect_color` 同色系 | 🟡 |
| SB-33 | 连接名与副标题 | 名称（12px）；副标题 = `{serverName · }`（若后端返回 serverName）+ `{方言标签}` + ` · ` + `{SQLite 文件名 | database 或“未选择数据库”}` + 只读时附加 ` · 只读` | 名称（12px）；副标题 = `{ConnectionKind::label()}` + ` · ` + `connection_target_label(profile)`（MySQL/MSSQL 显示 `host:port` 或 `host\instance`，SQLite 显示完整文件路径）；无 serverName、无 database 摘要、无只读后缀 | 🟡 |
| SB-34 | 环境徽标 | 始终显示 `.env-badge`：`开发` / `测试` / `生产`（来自 `input.env`，三态） | 仅 `profile.production == true` 时显示 `生产` 徽标；无“开发/测试”标记；右键有“标记为生产连接/取消生产标记” | 🟡 |
| SB-35 | 连接状态点 | `.connection-state` 7px 圆点，4 态 `is-ready / is-opening / is-error / is-closed`；`connectionStates` 聚合该连接所有标签会话与 browse 会话（ready 优先）；`title` 显示 `已连接 / 连接中 / 连接失败：原因 / 未连接` | 右侧 3.5px 圆点：`metadata.error.is_some()` → 红（danger）；`metadata` 存在 → 绿（success）；无元数据 → 灰（faint）；无悬停文案，无“连接中”状态 | 🟡 |
| SB-36 | 悬停删除按钮 | 行右侧有 22px `×` 删除按钮（`.connection-delete`），默认透明，行 hover 或键盘 focus 时显现；点击立即走删除流程（参考项目内部带确认） | 无悬停删除按钮；删除连接仅在连接右键菜单 `移除连接` | ⬜ |
| SB-37 | 连接行选中/高亮 | `active || browsing`（当前活动标签所属连接，或当前 browse 展开的连接）显示 `is-active` 样式 | 仅当前活动标签所属连接传入 `active=true` 显示高亮卡片 | 🟡 |
| SB-38 | 连接行提示 | `title="单击展开对象，双击新建查询，右键查看更多操作"` | 无整行 title 提示（仅箭头绘制） | 🟡 |
| SB-39 | 行高与布局 | 列表行紧凑布局（CSS 控制圆点/名称/状态点/徽标）；展开对象区左侧有 1px 竖线与 12px 缩进 `.connection-objects` | 卡片 42px 高、圆角 8px、活动卡片带边框与混色背景；展开内容在 `Frame` 内缩进（left 14 / right 4） | 🟡 |

### 3.4 连接点击 / 双击行为

| ID | 交互 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-40 | 单击连接（未展开） | 立即展开（`expandConnection` → 建立 browse 会话并加载对象树）；单击时若会话已就绪则顺带刷新（清 extras + 重拉 schema） | `header_response.clicked()` → 记录折叠状态翻转；展开/收起只是显示切换，不会加载服务器元数据；默认本身就是展开的 | 🟡 |
| SB-41 | 单击连接（已展开） | 延迟 250ms 收起；若 250ms 内发生第二次点击（双击）则清除定时器，不收起 | 立即收起（`record_collapsing_click`）；无延迟判定，因此双击时第一下会先切换收起/展开，产生闪动/状态来回切换 | ⬜ |
| SB-42 | 双击连接 | 阻止第二次 click，清除收起定时器，调用 `onNewQueryForConnection(id)` 新建**空白 SQL 标签** `查询 N`（`sql: ''`）并绑定该连接；不改变分组/排序/展开状态 | `header_response.double_clicked()` → `TreeAction::NewTab(id)` → `create_tab`：标题 `查询 N`，但 SQL 不是空白，而是 `-- 连接名 · Ctrl+Space 补全，F5 执行\nSELECT ... FROM <第一张表> LIMIT 100;`（或 `SELECT 1;`）；同时 `mark_used` 导致排序跳顶；还同步打开连接/加载元数据 | 🟡 |
| SB-43 | 点击展开箭头 | 独立箭头按钮 `stopPropagation` 后调用 `expandConnection`，与点击行主体逻辑一致 | 无独立箭头按钮 | 🟡 |
| SB-44 | 独立删除按钮点击 | 阻止冒泡后直接调用删除流程 | 无独立删除按钮 | ⬜ |

### 3.5 连接右键菜单逐项对照

参考实现（`Sidebar.tsx` 1341~1395）：`编辑连接`、`复制连接`、`查询`、`对象搜索…`、`刷新对象树`（browse 未就绪时禁用）、`新建表…`、`导出数据库…`、`断开连接`、`移到未分组`（已在未分组时禁用）、`删除连接`（danger）。

Rust 当前实现（`app.rs` 21940~22041）：`新建查询`、`新建表…`、`新建视图…`、`[MySQL/MSSQL] 新建存储过程…`、`[MySQL/MSSQL] 新建函数…`、`刷新对象树`、`导出数据库 SQL…`、`[MySQL] 导出用户与权限…`、`重命名…`、`分组…`、`[MySQL/MSSQL] 连接设置…`、`[MSSQL] SQL Server Agent…`、`复制连接`、`复制地址`、`测试连接`、`导出连接配置…`、`标记为生产连接 / 取消生产标记`、`移除连接`。

| 菜单项 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|
| 编辑连接 | ✅ 打开连接编辑弹窗（全类型，含 SQLite），保存后关闭该连接的 browse 会话并收起树，提示“左侧树已关闭” | 仅 MySQL/MSSQL 有 `连接设置…`（`open_server_for_profile`）；SQLite 无编辑入口（只能 `重命名…` 改名称或重新打开文件） | 🟡 |
| 复制连接 | 打开新建连接弹窗，prefill 名称为 `原名 副本`，由用户确认后保存 | 立即创建副本并保存（自动去重名为 `X 副本` / `X 副本 2` 等），复制连接配置与密码，无确认弹窗 | 🟡 |
| 查询 / 新建查询 | `查询`：新建空白查询标签并绑定连接/数据库 | `新建查询`：`create_tab` 生成默认查询模板 SQL 并执行元数据加载 | 🟡 |
| 对象搜索… | 有：针对该连接打开/复用对象搜索页签 | 无此菜单项（连接菜单里没有对象搜索入口） | ⬜ |
| 刷新对象树 | 有：仅在 browse 会话 `ready` 时可点；清空该会话所有表子对象缓存并重拉 schema；MSSQL 还会刷新 Agent 作业 | 有：始终可点；`refresh_metadata(id)` 同步重连并整连接重载全部数据库/对象；不会单独刷新 Agent 作业 | 🟡 |
| 新建表… | 有：以该连接为参数打开表设计“新建表”页签 | 有：`CreateTable(id)` 打开新建表弹窗 | 🟡（承载形态不同，Rust 为弹窗） |
| 新建视图… | 连接右键无此项（在数据库/文件夹菜单） | 有：`CreateView(id, current_database)`，依赖 `metadata.current_database` | ➕ |
| 新建存储过程… / 新建函数… | 连接右键无此项（在数据库/文件夹菜单） | MySQL/MSSQL 连接右键有；依赖 `metadata.current_database/current_schema` | ➕ |
| 导出数据库… | `导出数据库…`，可先让用户选目标库（非 SQLite 不传 database） | `导出数据库 SQL…`（传 `None`）；另有 MySQL 专属 `导出用户与权限…` | 🟡 |
| 断开连接 | `断开连接`：关闭该连接所有标签会话与 browse 会话，标签保留，下次执行会自动重连；无活动会话时提示 | 无“断开连接”概念（Rust 无长驻标签会话对象，每次执行/刷新自行建连） | ⬜ |
| 移到未分组 | 有；已在未分组时禁用 | 无；需通过 `分组…` 弹窗清空分组 | 🟡 |
| 删除连接 | `删除连接`（danger）：先 `confirm` 确认，移除配置与密码；关闭 browse 会话；已有标签保留并使用 `connectionSnapshot` 继续运行，关闭后不可重连 | `移除连接`：**无确认**，`remove_connection` 立即移除配置/密码，并逐个 `close_tab` 关闭该连接的所有标签 | ⬜（危险行为不一致） |
| 重命名… | 无独立项（通过编辑连接修改） | 有：`Rename(id)` 仅改显示名称弹窗，并同步更新已打开标签的 `connection_name` | ➕ |
| 分组… | 无（通过拖拽/分组菜单改名） | 有：`Group(id)` 弹窗修改单个连接分组字符串 | ➕ |
| 复制地址 | 无 | 有：复制 `connection_target_label`（`host:port` / `host\instance`） | ➕ |
| 测试连接 | 无（在连接编辑弹窗里测试） | 有：同步连接并执行 `SELECT 1`，结果写状态栏 | ➕ |
| 导出连接配置… | 连接右键已移除（参考注释明确“不再放在连接右键里”） | 连接右键里保留 `导出连接配置…`（导出全部） | 🟡 |
| 标记为生产连接 | 无（在连接编辑弹窗设置环境 env） | 有：切换 `profile.production` 并保存 | ➕ |
| SQL Server Agent… | 无（Agent 是连接展开后树内固定节点） | 有：MSSQL 连接右键打开 Agent 模态窗 | 🟡 |

### 3.6 新建 / 保存 / 编辑 / 删除连接对树的影响

| ID | 事件 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-50 | 保存新连接 | 只保存配置，不创建标签、不展开树；提示“双击连接打开对象树，右击选择‘查询’创建标签” | SQLite 保存后立即 `create_tab`（有默认 SQL 并激活）；MySQL/MSSQL 连接成功保存后也立即 `create_tab`；`connect_server_draft` 会 `metadata.remove` 后由 `create_tab` 同步加载元数据 | 🟡 |
| SB-51 | 编辑连接 | 重置该连接 browse 会话并关闭左侧树，原有标签会话保持；用户需重新双击打开树 | SQLite 编辑后 `Metadata::load` 重载并 `create_tab`；服务器连接编辑走 `connect_server_draft`，移除旧元数据后 `create_tab` 重载且树保持展开 | 🟡 |
| SB-52 | 删除连接 | 见上表：确认 + 保留标签（snapshot）+ 关闭 browse 会话 | 无确认 + 关闭所有该连接标签 + 删除 metadata/server_configs | ⬜ |
| SB-53 | 复制连接 | 打开创建弹窗预填副本，用户决定是否保存；不自动打开树 | 立即创建并保存副本，SQLite 立即加载元数据；服务器连接未加载元数据（直到打开/刷新） | 🟡 |
| SB-54 | 导入连接配置 | 导入后刷新连接列表；不自动打开树 | 导入后 `load_all_metadata`（仅 SQLite 重新加载）并保存；不自动创建标签 | 🟡 |

---

## 4. 连接展开、browse 会话、刷新与系统对象

### 4.1 展开连接与加载

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-60 | 展开即连接 | 点击展开 → `onOpenBrowseConnection(id)` → `ensureBrowseSession(id)` 异步建连；`browseViews[id].status` 变化驱动树内状态；同一连接再次展开已存在会话时无需重连（复用 `ready` 会话） | 展开只是 UI 折叠状态；无会话概念；服务器连接无元数据时只显示占位文案 `MySQL 查询已可用；对象树待接入` / `MSSQL 查询已可用；对象树待接入`（app.rs:21924） | ⬜ |
| SB-61 | 多连接同时展开 | `expandedConnections` 是 map，多个连接可同时保持展开；收起只清 `browseConnectionId` 指针，不关闭 browse 会话；其他已展开连接继续显示各自树数据 | 所有连接默认展开且共享同一份 `metadata` map（本身按连接存储，这点等价于多连接），但没有按连接的生命周期/状态/独立加载 | 🟡 |
| SB-62 | 非活动连接展开后的右键/操作 | `browseCanManage = expanded && connection.id === activeConnectionId`；对非活动连接的表/节点右键会先 `onEnsureConnectionTab(connection.id)`（找到/新建并激活属于该连接的查询标签），成功后才弹菜单；数据库切换/查询等操作也走该连接 | 无此概念：所有已加载元数据的连接上的右键/单击动作直接可执行（`create_tab` 会为该连接新建标签并激活，`open_table` 等同理）；没有“先确保活动标签”的中间步骤 | 🟡 |
| SB-63 | 展开已缓存数据库/文件夹 | 展开已加载过的数据库会 `onReloadDatabase` 强制重载该库对象（不清 extras）；展开 `表/视图/存储过程` 文件夹时也会 `onReloadDatabase(db)`；展开未缓存库调用 `onLoadDatabase` | 无展开触发加载/刷新；仅 `CollapsingHeader` 显示/隐藏 | ⬜ |
| SB-64 | 表子对象懒加载 | 展开表行箭头 → 若缓存无 extras 且未加载则 `onLoadTableExtras(database, table)`，加载中显示“正在加载表子对象…”；文件夹可单独刷新（`onReloadTableExtras`） | 无懒加载：`Metadata::load_*` 已把表列/索引/外键/CHECK/触发器全部装进 `TableMeta`；展开表行只显示已有字段 | ⬜ |

### 4.2 占位 / 错误 / 加载状态文案

| 场景 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|
| 连接正在打开 | 展开体内 `正在连接…` | 无（无 opening 态） | ⬜ |
| 连接失败 | 展开体内 `连接失败：{message}`（红色 `tree-error-text`，title 带原因）；连接状态点红点且 tooltip 有失败原因 | 展开体内显示 `metadata.error` 文本（danger 色）；状态点红点但无 tooltip；全局状态栏另有刷新失败文本（`刷新失败：{error}`） | 🟡 |
| 连接未连接/空闲 | `未连接` | 无 | ⬜ |
| 无可用数据库 | `没有可访问的数据库`（若 loading 中显示 `正在加载数据库…`） | 无此状态；`databases` 为空时走平铺分支并显示 `没有表或视图` | 🟡 |
| 数据库对象加载中 | 该库节点下 `正在加载对象…` | 无按库加载态；整连接同步加载 | ⬜ |
| 无表/视图 | 文件夹仍存在但计数 0（表/视图/存储过程）；MSSQL 无对象时 schema 不出现 | 仅当 tables/views 都为空且无 error 时显示 `没有表或视图`（app.rs:21915）；文件夹本身不渲染 | 🟡 |
| SQLite 未加载 | 参考无此概念（打开即连接） | `元数据加载中…`（app.rs:21927，实际 SQLite 通常在启动/保存时已加载） | 🟡 |

### 4.3 刷新路径对照

| ID | 刷新入口 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-70 | 连接右键「刷新对象树」 | 清空该 browse 会话全部 `tableExtras`，调用 `loadSchema` 重拉数据库列表与当前库对象；MSSQL 同时用 browse 会话刷新 Agent 作业 | `refresh_metadata(id)`：SQLite 直接 `Metadata::load`；MySQL/MSSQL 重新建连并 `Metadata::load_*`，**遍历全部数据库**全量加载；状态栏 `已刷新 name` / `刷新失败：...` | 🟡 |
| SB-71 | 数据库右键「刷新此库对象」 | 清空该会话所有表子对象缓存，仅强制重载目标数据库对象（其他库缓存不动） | 无数据库级刷新菜单/能力 | ⬜ |
| SB-72 | 文件夹展开刷新 | 展开 `表/视图/存储过程` 时强制重载该库对象 | 无 | ⬜ |
| SB-73 | 表子对象文件夹「刷新此项」 | `onReloadTableExtras(connection, db, table)` 强制重载该表约束/触发器/索引 | 无刷新子对象入口 | ⬜ |
| SB-74 | 表/视图/存储过程右键「刷新对象」 | 刷新对象所在库（清 extras 缓存 + 重载该库对象） | 无对象级刷新菜单 | ⬜ |
| SB-75 | 数据库右键「刷新此库对象」与展开重载差异 | 手动刷新会清全部表 extras；仅展开重载不清，避免展开中的文件夹变空 | 无对应能力 | ⬜ |
| SB-76 | 顶栏刷新全部 | `reconnectAll`：重连活动/已绑定标签会话并刷新对象树（既有文档 EV-01 已记录：Rust 当前 `refresh_all_objects` 只刷新元数据并重跑当前表数据查询，不重连标签会话） | `refresh_all_objects`：对所有连接 `refresh_metadata`（SQLite + 服务器全量同步重载），若当前标签为表数据页且无运行中 job 则 `run_table_query` 重跑；状态 `已刷新全部连接与对象树` | 🟡 |
| SB-77 | 展开连接时自动刷新 | 收起后再展开一个已 `ready` 的 browse 连接：清空 extras 并 `onRefreshBrowse(id)` | 无 | ⬜ |

### 4.4 “显示系统对象”开关

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-80 | 开关归属 | 每个 browse 会话独立 `view.showSystemObjects`；连接展开、会话 ready 后才渲染开关 | 全局 `settings.show_system_objects`；每个展开连接内都显示同一个复选框，状态共享 | 🟡 |
| SB-81 | 可用性 | `sqlite` / `mssql` 可用；其他方言 `disabled`，hover 提示“当前连接类型没有可显示的系统对象”；`schemaLoading` 期间禁用 | `system_supported` 判定 SQLite / MSSQL；其他方言 `add_enabled(false, ...)` 并带相同含义的 hover 文案；无 loading 禁用态 | 🟡 |
| SB-82 | 切换行为 | `toggleBrowseSystemObjects(id, next)`：更新该 browse 会话开关，清空该会话 `dbObjectsByTab` 缓存后以新开关重新 `loadSchema`（异步） | `TreeAction::ToggleSystemObjects(value)`：写全局 settings、保存、`refresh_all_metadata()`——**只遍历并刷新 MySQL/MSSQL 连接**（SQLite 跳过）；状态栏无专门提示 | 🟡 |
| SB-83 | SQLite 实际效果 | 支持，会按开关重新拉取 schema（是否包含 `sqlite_*` 由后端 `includeSystemObjects` 决定） | 界面可勾选，但影响不到 SQLite：`Metadata::load` 的 SQLite 查询固定 `name NOT LIKE 'sqlite_%'`，且 `refresh_all_metadata` 不刷新 SQLite；该开关对 SQLite **无实际效果** | ⬜（功能缺口） |
| SB-84 | MySQL/MSSQL 系统库 | 后端返回全部数据库（含系统库）但按开关过滤对象；系统库默认收起、弱化显示 `系统` 标签 | 非系统模式下 `load_mysql` / `load_mssql` 直接按 `schema_filter` / `database_id > 4` 不返回系统库；勾选后把 master/msdb/sys/model 或 mysql/sys/performance_schema 等作为普通数据库节点加载并显示，无“系统”标签、无默认特殊收起 | 🟡 |

---

## 5. 对象树层级与节点展示

### 5.1 总体层级对照

参考项目（`ObjectTree.tsx`）：

```
连接（Sidebar 渲染连接行与展开容器）
├─ [SQLite] 表(n)
│            └─ 表行（箭头按需加载）→ 约束(n) / 触发器(n) / 索引(n) → 明细行
│            └─ 视图行
│            └─ 存储过程行（SQLite 不显示 存储过程 文件夹）
├─ [MySQL/MariaDB/Percona] 数据库行（当前库/状态/系统标签，默认仅当前库展开）
│            ├─ 表(n) / 视图(n) / 存储过程(n)（文件夹始终渲染，含 0）
│            └─ 对象行 → 表子对象文件夹 → 明细行
└─ [MSSQL] 数据库行
             ├─ 表(n) → 按 schema 分组（schema 行带计数、默认单 schema 展开）→ 对象行
             ├─ 视图(n) → 按 schema 分组 → 对象行
             └─ 存储过程(n) → 按 schema 分组 → 对象行（type=function 的条目不展示）
```

Rust 版（`show_connection_entry` / `show_table_group` / `show_routine_groups`）：

```
连接卡片（42px）展开 Frame
├─ 显示系统对象 复选框
├─ error 文本（若有）
├─ [MySQL/MSSQL，且 metadata.databases 非空] 数据库组（CollapsingHeader "db · status"）
│       ├─ [MSSQL] 收集表/视图/存储过程中出现的 schema（BTreeSet 排序）→ schema 组（默认当前库展开）
│       │       ├─ 表 (n) 文件夹 → 表行 → 展开显示：列 / 索引 (n) / 外键 (n) / CHECK 约束 (n) / 触发器 (n)
│       │       ├─ 视图 (n) 文件夹 → 视图行（同样展示 table 内子对象）
│       │       └─ 存储过程 (n)、函数 (n)（非空才建组，默认收起）
│       └─ [MySQL] 表 (n) / 视图 (n) / 存储过程 (n) / 函数 (n) → 对象行
└─ [无 databases 时] 表 (n) / 视图 (n) / 存储过程 (n) / 函数 (n)（SQLite 走这里）
```

### 5.2 层级结构明细差异

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-90 | 多库层 | 仅 `mssql/mysql/percona/mariadb` 显示数据库层；SQLite 无数据库层 | MySQL/MSSQL 在 `metadata.databases` 非空时显示数据库层；SQLite 无 | ✅ |
| SB-91 | MSSQL 分组先后 | 数据库 → `表/视图/存储过程` 文件夹 → schema 分组 → 对象 | 数据库 → schema 分组 → `表/视图/存储过程/函数` 文件夹 → 对象；**schema 在文件夹之上，与参考相反** | ⬜ |
| SB-92 | MySQL 分组 | 数据库 → `表/视图/存储过程` 文件夹 → 对象（不按 schema 分组） | 数据库 → `表/视图/存储过程/函数` 文件夹 → 对象 | 🟡（多“函数”组） |
| SB-93 | 存储过程 / 函数 | 只有 `存储过程` 一个文件夹；`SchemaObject.type === 'function'` 树中不展示（注释明确“对象树暂不展示”）；SQLite 不显示存储过程文件夹 | 分为 `存储过程 (n)` 与 `函数 (n)` 两个折叠组，均只在非空时显示；SQLite 不显示（通常无 routines） | 🟡 |
| SB-94 | 空文件夹 | `表/视图/存储过程` 始终渲染，计数可显示 0 | `show_table_group` 在列表为空时直接 return；`show_routine_groups` 空 kind 跳过；空文件夹消失 | 🟡 |
| SB-95 | 计数位置/语义 | 文件夹标题 `表` + 右侧 `.tree-count` 数字（搜索时为过滤后数量）；组/schema 行同样右侧计数；MSSQL schema 计数为该 schema 下对象数 | 文件夹标题直接拼成 `表 (n)` / `存储过程 (n)`；schema 标题只有 schema 名无计数；连接内数据库标题 `db · 状态` 无计数 | 🟡 |
| SB-96 | 文件夹/schema 排序 | 文件夹固定顺序 表 → 视图 → 存储过程；schema 按 `localeCompare` 排序；组内对象沿用后端返回顺序 | 文件夹固定顺序 表 → 视图 → 存储过程 → 函数；MSSQL schema 用 `BTreeSet` 字典序；表/视图/存储过程顺序沿用后端 SQL `ORDER BY` | 🟡 |
| SB-97 | 表行是否显示列 | 树中不展示列；列/主键/约束等通过“表结构详情…”或“编辑表结构…”弹窗/页签查看 | 表行可展开，直接内联显示所有列（PK/AUTO 标签、列名、类型、注释） | ➕（Rust 独有展示方式） |
| SB-98 | 树节点图标 | 表/视图/存储过程/库/文件夹/明细均有 `Icon`（table/view/script/database/folder/chevron 等） | 连接卡片使用自绘箭头；表/视图/存储过程/数据库/文件夹基本使用 egui `CollapsingHeader` 默认箭头与纯文本，无类型图标 | 🟡 |
| SB-99 | 缩进与层级线 | 固定 padding 阶梯（tree-child 34px、child-2 54、child-3 72、child-4 92、child-5 112），`.connection-objects` 有左竖线 | 依赖 egui `CollapsingHeader` 默认缩进和 `Frame` 内边距；无连接对象竖向引导线 | 🟡 |

### 5.3 数据库节点细节

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-100 | 当前库标识 | 当前库行 `is-current`（文字加粗/高亮）并在名称右侧显示 `当前` 标签 | 数据库组标题为 `{database} · {status}` 或 `{database}`；无“当前”标识（仅靠默认展开区分） | 🟡 |
| SB-101 | 系统库标识与默认态 | `isSystemDatabase` 的库显示 `系统` 标签且弱化颜色；即使为当前库默认也收起（除非搜索）；当前库才默认展开 | 系统库开启后作为普通数据库显示；`collapsed_is_open(..., current_database == Some(db))` 默认展开，无“系统”标签/弱化态 | 🟡 |
| SB-102 | 数据库状态文本 | 读取 `databaseStatusText(database)`：state 或 mirroring 状态映射为中文（联机/恢复中/脱机/镜像同步中 等）；状态着色（warning/error/mirror） | `metadata.database_status.get(database)` 直接拼在标题后：`db · status`；仅字符串，无分级着色、无镜像/可用性组结构化状态 | 🟡 |
| SB-103 | 数据库 hover 提示 | 多行 title：库名（系统库标注“默认收起”）、状态：标签（stateDesc）、镜像角色/同步/安全级别/伙伴/见证及状态、不可访问提示 | 无数据库节点 hover 详情 | ⬜ |
| SB-104 | 不可访问库（恢复中 / 镜像 secondary 等） | `DatabaseInfo.accessible=false`：行弱化 `is-inaccessible`，展开箭头禁用，名称点击无效，菜单项禁用，状态点说明；不尝试加载对象 | Rust `Metadata.databases` 只有 `Vec<String>` 与 `database_status` 文本，模型层无 `accessible/state/mirroring`；所有数据库都按可展开渲染，可能对不可用库加载失败；无禁用逻辑 | ⬜ |
| SB-105 | 点击数据库名 | 非当前库：`onSelectDatabase(db)`（对 browse 会话执行切库/切换当前库）并展开，已有缓存时重载；当前库：展开/收起并加载或重载对象 | 数据库标题就是 `CollapsingHeader`：点击仅展开/收起并记录折叠状态，**不会切换当前数据库**，无“设为当前库”；切库只在 SQL 编辑器工具栏数据库下拉中完成 | ⬜ |
| SB-106 | 数据库右键菜单 | `设为当前库`（当前库或不可访问时禁用）、`新建查询`、`在数据库中搜索…`、`新建表…`、`新建视图…`、`导出数据库…`、`刷新此库对象`、`复制数据库名`（不可访问时除复制外禁用） | MySQL 数据库右键仅有：`新建视图…`、`新建存储过程…`、`新建函数…`、`导出此库 SQL…`；MSSQL 数据库右键仅有 `导出此库 SQL…`；无新建查询/设为当前库/对象搜索/新建表/刷新此库/复制数据库名 | ⬜ |
| SB-107 | 数据库对象加载态 | 标题下可显示 `正在加载数据库…` / `正在加载对象…` | 无 | ⬜ |

### 5.4 对象行展示细节

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-110 | 表/视图/过程名称显示 | `objectLabel`：MSSQL 若 `name` 以 `schema.` 开头则去掉 schema 前缀显示短名；图标 + 文本 | 直接显示 `table.name` / `routine.name`；无图标；MSSQL metadata 中 name 已为短名（schema 单独存储），效果接近但无前缀剥离逻辑 | 🟡 |
| SB-111 | 表行展开控件 | 表行左侧独立 `tree-chevron-btn`（`data-tree-chevron`，带 aria 标签“展开 X 的约束、触发器和索引”），初始不展开；视图行无箭头 | 所有表/视图行都带 egui `CollapsingHeader` 箭头；表/视图均可展开显示列与子对象；初始默认由 `DBCRAFT_EXPAND_TABLES` 环境变量决定（默认收起） | 🟡 |
| SB-112 | 行选中态 | `selectedKey` 记录当前点击对象（key = db + type + name），`is-selected` 背景高亮；点击明细行不改变选中 | 无行选中状态/选中样式 | ⬜ |
| SB-113 | 悬停提示 | 表：`查询 X（双击查看数据）`；视图：`打开视图 X 的定义`；存储过程：`打开存储过程 X 的定义`；明细行带各自提示 | 表/视图行无 tooltip；触发器 label 有 `打开触发器 X 的 SQL`；routine label 有 `打开{存储过程/函数} X 的定义`；数据库/文件夹无 | 🟡 |
| SB-114 | 对象数量上限 | 每个文件夹最多渲染 200 项，超出显示 `显示更多（剩余 N）` 按钮，每次 +200（按文件夹独立计数） | 无上限、无分页/虚拟化；全部渲染 | ⬜ |
| SB-115 | 键盘导航 | 整棵树容器 `role="tree"` 管理：↑/↓ 移动行、Home/End 首尾、→ 展开/进入首子、← 收起/回父、Enter/Space 触发点击；焦点进入容器自动聚焦首行；`tree-row:focus-visible` 有样式 | 无树级键盘导航；egui 控件自身可 Tab 聚焦但方向键行为不等价 | ⬜ |
| SB-116 | 折叠状态记录 | 展开键 `db:...` / `tables:...` / `views:...` / `procedures:...` / `schema:...` 等，由 `onToggleExpanded` 写入并按连接持久化 | 仅连接/分组/数据库/schema 写入 `collapsed_tree_nodes`；文件夹（表/视图/存储过程/函数）和表行折叠由 egui 内部 ID 记忆，未进入 settings 持久化 | 🟡 |

### 5.5 对象点击行为对照

| ID | 操作 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-120 | 单击表行 | `selectObject` + `openTableFromBrowse`：① 若当前活动标签属于同一连接且不是特殊页签/表数据页，则直接把活动标签 SQL 替换为表预览 SQL（多库时先确保会话切到该表所在库），并提示“已填入 X 查询，按 Ctrl+Enter 执行。”——**不自动执行**；② 否则新建 `查询 · {name}` 标签，填入预览 SQL（`buildTablePreviewSql`，默认 LIMIT/TOP 100），建立/切换会话到目标库——**不自动执行** | `TreeAction::QueryTable` → `select_preview_sql`（SQLite/MySQL `SELECT * FROM ... LIMIT 100;`，MSSQL `SELECT TOP 100 * FROM ...;`）→ `create_tab_with_sql(id, sql, true)`：**总是新建标签**（不复用空白标签），并且第三参 `auto_run=true` **立即执行**预览查询 | 🟡（新建/复用、是否自动执行均不一致） |
| SB-121 | 双击表行 | `onOpenTableData(name, 'table', database)`：新建表数据页标签（标题 `表 · [db.]name`，页大小 200），加载表元数据、构造分页 SQL 并自动执行（`internal: true`） | `response.double_clicked()` → `TreeAction::TableData` → `open_table`：新建标签（`create_tab`），标题 `表 {label}`，`page_size=200`，`run_table_query` 自动执行；另外 `open_table` 会处理 SQLite 无主键 rowid、`DBCRAFT_AUTO_EDIT` / `DBCRAFT_AUTO_INSERT` 环境变量等 Rust 侧细节 | ✅（主体对齐；标签标题格式略有差异） |
| SB-122 | 单击视图行 | `openOnce('definition:...')`（同键 400ms 去重）→ `openObjectDefinitionFromBrowse`：用该连接 browse 会话执行 `ddl.get` 取 DDL，新建查询标签 `定义 · {name}` 并载入 DDL；视图双击无独立处理（仍按单击去重） | 单击/双击均走 `ShowDdl`（先 `allow_definition_open` 400ms 去重）→ 读取 DDL（SQLite 查 `sqlite_schema`、MySQL `SHOW CREATE TABLE/VIEW`、MSSQL 用 `OBJECT_DEFINITION` 或元数据拼装）→ `open_ddl_tab` 新标签 `定义 · {name}` | ✅（主体对齐；Rust 通过临时建连读 DDL，参考走 browse 会话） |
| SB-123 | 单击存储过程行 | 打开定义标签（与视图相同的 DDL 读取流程） | `ShowRoutine` → `show_routine_sql`（MySQL 用 `SHOW CREATE PROCEDURE/FUNCTION`，MSSQL 用 `OBJECT_DEFINITION`；SQLite 提示不支持）→ `open_ddl_tab` 标题 `定义 · {name}`；400ms 去重 | ✅ |
| SB-124 | 存储过程右键「生成调用 SQL」 | 有：`onOpenProcedure(name, database)` | 有：`CallRoutine` → `open_routine_call` | ✅ |
| SB-125 | 存储过程双击 | 无单独动作（双击会触发 click，被 400ms 去重） | 无单独 double 分支；click 同样由 400ms 去重防止双开 | ✅ |
| SB-126 | 打开动作的会话前置条件 | 视图/存储过程/明细查看 SQL 依赖 browse 会话 `ready`，未就绪会提示“对象树连接尚未就绪，请重新展开连接后再试。”；表数据打开则独立建标签会话 | Rust 无 browse 会话，相关 DDL/数据动作各自临时连接或通过新标签会话执行，不检查树会话状态 | 🟡 |

### 5.6 对象右键菜单对照

#### 表 / 视图（`objectMenu`，参考 `Sidebar.tsx` 1513~1577；Rust `show_table_group` 22329~22433）

| 菜单项 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|
| 打开表数据 / 打开视图数据 | 有：表显示 `打开表数据`，视图显示 `打开视图数据` | 仅 `查看表数据`（表与视图共用该文案，视图时也写“查看表数据”） | 🟡 |
| 查询前 100 行 | 无此菜单项（单击表行即预览） | 有：`查询前 100 行` → `QueryTable`（会自动执行） | ➕ |
| 查看 / 复制 DDL | `复制 DDL`（复制到剪贴板） | `查看 SQL`（打开 DDL 标签）；无直接“复制 DDL”菜单项 | 🟡 |
| 编辑表结构… | 表：打开表设计页签（编辑模式） | 无对应“编辑表结构”总入口；拆成 `添加列…`、`删除列…`、`重命名列…`、`修改列类型…`、`新建外键…`、`新建 CHECK 约束…`、`新建触发器…`、`编辑表注释…`、`重命名表…`、`重建表…`（仅 SQLite）、`清空表…` 等细项 | 🟡 |
| 表结构详情… | 有：打开 `TableStructureDialog` | 无统一表结构详情弹窗；列信息内联在树中 | 🟡 |
| 管理索引… | 有：打开索引管理弹窗（建/删合并） | 有 `新建索引…`；索引的编辑/删除在表展开后的索引行右键菜单里 | 🟡 |
| 新建索引 / 添加列 / 删除列 / 重命名列 / 修改列 / 新建外键 / 新建 CHECK / 新建触发器 | 无（在表设计/结构弹窗内） | 有（Rust 独有直接菜单入口，依赖 `can_edit`） | ➕ |
| 编辑视图定义… | 无（参考对象右键菜单未提供视图定义编辑入口，视图可在右侧标签/结构弹窗中处理） | 有：视图专属 `编辑视图定义…` | ➕ |
| 编辑表注释… / 重建表… / 清空表… | 无（参考菜单无这些项；重建/清空等可能在表设计或其它工具中） | 有（按方言和 `can_edit` 显示） | ➕ |
| 复制名称 | `复制名称` | `复制名称` + `复制限定名`（Rust 多一项） | ➕ |
| 重命名表… | 有：`重命名表…` | 有：`重命名表…` | ✅ |
| 删除表… / 删除视图… | 有：danger 项 `删除表…` / `删除视图…` | 有：`删除表…` / `删除视图…`（`DropObject` 二次确认走 `pending_drop`） | ✅ |
| 刷新对象 | 有：重载对象所在库 | 无 | ⬜ |
| 菜单项条件 | 仅对 `activeConnectionId` 连接可直接弹出；非活动连接先激活标签 | `can_edit` 控制：MSSQL 仅当前库 schema 的 `can_edit=true`，其他库 false；MySQL/SQLite 恒 true；没有“先激活连接标签”逻辑 | 🟡 |

#### 存储过程（参考 `objectMenu` 1474~1512；Rust `show_routine_groups` 22498~22544）

| 菜单项 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|
| 生成调用 SQL | 有 | 有：`生成调用 SQL` | ✅ |
| 编辑定义… | 有：打开存储过程定义编辑（`editProcedureDefinition`）；扩展存储过程禁用并显示说明 | 无“编辑定义…”入口；有“查看定义”（打开 DDL 标签）；`ShowRoutine` 为只读查看 | 🟡 |
| 查看定义 | 无独立项（单击行即看定义，另有“编辑定义…”） | 有：`查看定义` | ➕ |
| 刷新对象 | 有 | 无 | ⬜ |
| 复制 DDL | 有（扩展存储过程禁用） | 无 | ⬜ |
| 复制名称 | 有 | 有（另有 `复制限定名`） | 🟡 |
| 重命名… | 无（参考 UI 无此菜单项） | 有：`RenameRoutine` | ➕ |
| 删除存储过程… | 有：danger，扩展存储过程禁用 | 有：`删除…`（红色文字，无 extended 禁用概念）；Rust 对函数也使用同一删除项文案 `删除…` | 🟡 |
| 函数节点 | 树中不展示函数 | 有 `函数 (n)` 分组，右键同存储过程菜单 | 🟡 |

#### 数据库 / 文件夹 / schema / 表子对象文件夹 / 明细节点菜单

参考实现（`renderNodeMenu` 972~1190）：

| 节点 | 参考菜单项 | Rust 当前实现 | 状态 |
|---|---|---|---|
| 数据库 | 设为当前库、新建查询、在数据库中搜索…、新建表…、新建视图…、导出数据库…、刷新此库对象、复制数据库名 | 仅 MySQL 有新建视图/存储过程/函数 + 导出此库 SQL…；MSSQL 仅导出此库 SQL… | ⬜ |
| 文件夹（表/视图/存储过程） | 表文件夹：新建表…；视图文件夹：新建视图…；两者及过程文件夹均有：新建查询、在数据库中搜索…、刷新此库对象、复制数据库名 | 文件夹标题无右键菜单 | ⬜ |
| MSSQL schema | 新建表…、新建查询、刷新此库对象、复制 schema 名 | schema 标题无右键菜单 | ⬜ |
| 表子对象文件夹（约束/触发器/索引） | 新建约束 / 新建触发器 / 新建索引（打开带创建模板的查询标签）、刷新此项、表结构详情…、复制名称 | 无“约束/触发器/索引”分文件夹节点；对应有独立 `索引 (n)` / `外键 (n)` / `CHECK 约束 (n)` / `触发器 (n)` 分组头，分组头本身无右键菜单 | ⬜ |
| 明细节点 | 查看 SQL（约束/触发器/索引分别读取对应 DDL）、复制名称、索引→删除索引…、触发器→删除触发器… / 启用触发器 / 禁用触发器（仅 MSSQL `canToggle`）、表结构详情… | 无统一“明细节点”；列行菜单：编辑列属性…；索引行菜单：编辑索引…、删除索引…；外键行：编辑外键…、删除外键…；CHECK 行：删除 CHECK 约束…；触发器行：查看定义、删除触发器…（点击触发器名/查看定义打开 SQL）；无复制名称/表结构详情/触发器启停 | 🟡 |

---

## 6. 表子对象（列 / 索引 / 约束 / 外键 / CHECK / 触发器）

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-130 | 子对象模型 | `TableExtras { constraints: {name, kind}[], triggers: {name, disabled, sql?}[], indexes: {name, unique, columns}[] }`，按需通过 IPC `tableExtras` 获取 | `TableMeta` 直接内嵌：`columns`、`indexes`（含 unique/primary/droppable/columns/included/filter）、`foreign_keys`（含列/引用表/引用列/on_delete/on_update）、`check_constraints`（name/expression）、`triggers`（name/timing/events）；元数据加载时同步取回全部 | 🟡 |
| SB-131 | 展开入口 | 表行左侧箭头展开；首次加载显示“正在加载表子对象…” | 表行 `CollapsingHeader` 展开；无 loading 文案（数据已在内存） | 🟡 |
| SB-132 | 子对象分组 | 固定三个文件夹：`约束`（PRIMARY KEY / UNIQUE / FOREIGN KEY / CHECK / DEFAULT 合并）、`触发器`、`索引`，默认展开；文件夹不可空隐藏（只要 extras 存在就显示，空计数 0）；无分组隐藏逻辑 | 有内容才显示的分组：`索引 (n)`、`外键 (n)`、`CHECK 约束 (n)`、`触发器 (n)`；无“约束”合并文件夹、无默认约束/DEFAULT 展示、无非空也显示空文件夹 | 🟡 |
| SB-133 | 列展示 | 树中不显示列 | 展开表行直接列出所有列：`PK`、`AUTO` 弱标签 + 列名 + 数据类型 + `· 注释` | ➕ |
| SB-134 | 约束行 | 名称 + 右侧 `kind` 类型标签；点击行 `onOpenDetail` → 读取对应约束 DDL 并打开查询标签 `约束 · {name}`（同键 400ms 去重） | 外键行显示名称 + `(列) → 表(列)` + 下一行 `ON DELETE .. · ON UPDATE ..`；CHECK 行显示名称 + 表达式；PK/UNIQUE 未单列（索引中显示 PK/UNIQUE）；外键/CHECK 无点击查看 DDL 行为 | 🟡 |
| SB-135 | 索引行 | 名称 + 右侧 `UNIQUE` / `INDEX` 标签；hover title 显示 `列1, 列2（点击查看索引 SQL）`；点击行查看索引 DDL（`索引 · {name}` 查询标签） | 显示 `UNIQUE`（若有）+ 名称 + 列列表 + `PK`（若主键）；可右键编辑/删除（`can_edit && droppable`），无点击查看 SQL | 🟡 |
| SB-136 | 触发器行 | 名称（+ `禁用` `agent-job-tag` 标签）；点击行查看触发器 SQL（`触发器 · {name}` 查询标签）；MSSQL 支持右键启用/禁用 | 触发器 label 可点击且带 tooltip，点击打开触发器 SQL 标签；同时显示 timing + events 摘要；右键查看定义/删除触发器…；无禁用状态字段与启停操作 | 🟡 |
| SB-137 | 触发器面包屑/修饰信息 | 显示名称 + 禁用标签；trigger 行 title 也提示“点击查看触发器 SQL” | 行内显示 `时间 + 事件`（如 `AFTER INSERT`），名称在左；无禁用态 | 🟡 |
| SB-138 | 子对象点击/菜单 | 统一明细节点行为：点击打开 SQL；右键菜单含查看 SQL、复制名称、删除项、表结构详情、触发器启停 | 各分组行交互不统一：仅触发器可点击打开 SQL；索引/外键/CHECK 只能右键弹编辑/删除菜单；列只能右键编辑列属性 | 🟡 |
| SB-139 | 子对象文件夹默认打开 | 三个文件夹默认 `open(key, true)`（即全部展开） | 索引/外键/CHECK/触发器均为 `CollapsingHeader` 默认收起（除 CHECK/触发器在 `DBCRAFT_EXPAND_TABLES` 下默认展开；索引/外键 `show` 未设 `default_open`） | 🟡 |
| SB-140 | 触发器 `sql` 字段 | `TableTriggerInfo.sql` 保留原始创建语句，用于 SQLite 重建等 | `TriggerMeta` 无 sql 字段；查看触发器 SQL 时按需查库（SQLite 查 `sqlite_schema`、MySQL `SHOW CREATE TRIGGER`、MSSQL `OBJECT_DEFINITION`） | 🟡 |
| SB-141 | 外键/CHECK 元数据展示 | 合并进 `约束` 文件夹，不显示列映射/ON DELETE 细节（仅名称+类型标签） | 外键显示列映射与 ON DELETE/UPDATE；CHECK 显示表达式 | ➕（Rust 信息更多） |
| SB-142 | 表扩展信息刷新 | 支持单表 `刷新此项`，也支持“刷新对象”/“刷新此库对象” | 无单表刷新；只有整连接刷新 | ⬜ |

---

## 7. SQL Server Agent 节点

| ID | 功能点 | 参考实现 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-150 | 展示位置 | 仅 MSSQL 且连接展开、browse 会话 `ready` 时，在连接对象树底部渲染 `SQL Server Agent` 折叠节点（`renderAgentSection`） | 树中无 Agent 节点；仅连接右键菜单出现 `SQL Server Agent…`（MSSQL），点击打开独立模态窗 `show_agent_window` | ⬜ |
| SB-151 | 层级结构 | `SQL Server Agent` 节点头（箭头 + play 图标 + 文本，默认展开）→ `作业` 文件夹头（箭头 + folder 图标 + 计数：加载中显示 `…`、否则当前过滤后数量）→ 作业列表；各部分独立折叠（`agent` 默认展开，`jobs` 默认收起） | 模态窗：顶部“刷新”按钮 + `作业列表来自 msdb.dbo.sysjobs` + 分隔线；左侧作业列表；右侧选中作业详情（名称/启用状态/描述/操作按钮/最近历史） | 🟡（功能有，承载形态与入口不同） |
| SB-152 | 作业加载 | 展开 `作业` 或满足条件下自动加载；正在加载显示 `正在加载作业…`；失败显示红色错误文本（title 为错误原因）；无缓存且未展开时显示 `展开后加载作业`；没有作业时列表为空（不额外提示） | `open_agent_window` 同步 `load_agent_jobs`（每次连接临时会话执行 SQL）；失败在窗内红色错误；无作业显示“没有作业或无法读取 msdb”；无 loading 占位（同步阻塞） | 🟡 |
| SB-153 | 作业自动刷新 | 当 `作业` 文件夹展开时每 30 秒 `loadAgentJobs` 自动刷新一次（按连接分别判断，组件卸载清理 interval） | 无定时刷新；只有手动点击窗内“刷新” | ⬜ |
| SB-154 | 作业行显示 | 状态圆点（启用为绿 `is-on` / 禁用为灰 `is-off`）+ 作业名；`multiServer` 显示 `MSX` 标签；禁用显示 `禁用` 标签；`is-active` 高亮（当前活动 Agent 详情页签的作业或本地选中）；title 提示启用状态/上次运行时间/运行状态/多服务器 + “单击选中，双击打开详情” | 左侧 `selectable_label`，禁用时文本追加 `（已禁用）`；无状态圆点、无 MSX/禁用标签、无上次运行时间提示；无本地选中高亮之外的“活动作业”联动 | 🟡 |
| SB-155 | 作业单击 / 双击 / 键盘 | 单击选中（`selectedAgentJob`）；双击 `onOpenAgentJob` 打开/复用 `作业 · {name}` 详情页签；Enter 键等同打开详情 | 单击选中并加载该作业历史到右侧详情区；无双击动作、无 Enter 打开页签、无独立 Agent 详情页签概念 | 🟡 |
| SB-156 | 作业右键菜单 | `打开详情`、`启动作业`（多服务器/已禁用/运行中禁用）、`停止作业`（多服务器禁用；执行前 `confirm` 警告会中断运行）、`禁用/启用`（多服务器禁用；禁用前 `confirm` 提示后续计划不再运行）、`复制名称` | 模态窗内按钮：`启动`、`停止`、`启用/禁用`、`复制 sp_update_job 脚本`；无右键菜单、无多服务器禁用判断（按 `AgentJob` 字段？Rust `AgentJob` 结构需确认不含 multiServer/running 也无需）；无执行前确认弹窗（`run_agent_action` 直接执行） | 🟡 |
| SB-157 | Agent 与标签/状态联动 | `activeAgentJob` 来自当前活动 `agent-detail` 页签；切换页签会高亮对应作业；刷新全部/连接刷新时会同步刷新 Agent 作业 | Rust Agent 模态窗独立，与标签/当前活动状态无联动；刷新连接不会刷新 Agent 作业 | 🟡 |
| SB-158 | 作业列表排序/数量 | 取 `api.agent.list(sessionId, '', 0, 1000)`，直接按返回顺序展示，搜索时按名称过滤 | `load_agent_jobs` 执行 `mssql_agent_jobs_sql()` 解析为 `Vec<AgentJob>`；同样不按搜索过滤（全局搜索不涉及 Agent）；限制未明确（SQL 中无 1000 上限，需按 SQL 实现确认） | 🟡 |

---

## 8. 展开状态与持久化

| ID | 状态项 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-160 | 搜索关键字 | 组件本地 `treeQuery`，重启不保留 | `self.connection_search` 内存字段，重启不保留 | ✅ |
| SB-161 | 连接展开 | 本地 `expandedConnections`，重启全部收起；编辑/删除/断开后对应项消失自动收起 | `collapsed_tree_nodes` 中 `connection:<id>`，默认展开；清除连接时不会主动清理旧 key（`remove_connection` 未清理 `collapsed_tree_nodes` 中该连接相关键） | 🟡 |
| SB-162 | 分组折叠 | 本地 `collapsedGroups`，不持久化 | `settings.collapsed_tree_nodes` 持久化 `group:<name>` | 🟡 |
| SB-163 | 数据库/schema/文件夹展开 | `localStorage` 按连接持久化；`extras:/constraints:/triggers:/indexes:` 不持久化 | `settings.collapsed_tree_nodes` 持久化连接/组/数据库/schema；表/视图文件夹、表行、列、索引等依赖 egui 内存；`DBCRAFT_EXPAND_TABLES` / `DBCRAFT_EXPAND_ROUTINES` 控制部分默认展开 | 🟡 |
| SB-164 | 表子对象展开 | `extras:` 与三个子文件夹键不跨重启保留（避免空壳），由用户展开再懒加载 | 无懒加载缓存淘汰问题（数据常驻 `Metadata`），表行展开状态是否跨重启取决于 egui 持久化配置，不是 settings 字段 | 🟡 |

---

## 9. 视觉与文案细节清单

| ID | 点 | 参考项目 | Rust 当前实现 | 状态 |
|---|---|---|---|---|
| SB-170 | 侧栏头部按钮顺序/样式 | `sidebar-heading` 中 `连接` 在左，右侧依次为导入导出图标按钮、新建连接图标按钮 | 左侧 `连接`，右侧 `right_to_left` 布局先加「新建连接」再加「导入 / 导出连接配置」，即新建在最右；均为 `toolbar_icon_button` 工具图标样式 | 🟡 |
| SB-171 | 菜单打开方式 | 头部导入导出菜单为应用自绘 `ContextMenu`（带二级子菜单），点击外部关闭；右键菜单同样自绘 | egui `Popup::menu` / `response.context_menu`；样式更接近系统 egui 菜单（既有 UI 文档未将其列为已统一组件） | 🟡 |
| SB-172 | 连接卡片 | 参考连接行是紧凑列表行（`connection-item`），含圆点/名称/副标题/状态点/环境徽标/悬停删除按钮/独立展开箭头列 | 42px 卡片，左侧 3px 方言色条 + 独立背景卡片、圆角 8、活动/悬停背景与边框混色；无删除按钮/独立箭头/环境三态徽标 | 🟡 |
| SB-173 | 生产标签 | `env-prod` 显示 `生产`（三态环境标签之一，始终渲染对应标签） | 仅 `production=true` 时右侧显示 `生产` 徽标（9.5px） | 🟡 |
| SB-174 | 数据库行样式 | 当前库加粗；系统库弱化；不可访问库 `opacity .62` 且箭头禁用；状态文本按 `warning` / `error` / `mirror` 着色 | 统一 egui CollapsingHeader 文本色；无当前加粗、无系统库弱化、无不可访问禁用样式、无状态分级着色 | 🟡 |
| SB-175 | 树内空态文案样式 | `.tree-empty` 缩进对齐当前层级；错误红字可换行且 title 显示原因 | `ui.weak(...)` 弱文本；错误用 `ui.colored_label(tokens.status.danger, error)`；无多行 title 细节 | 🟡 |
| SB-176 | 行 hover/press 反馈 | `.tree-item:hover` 背景 `panel-soft` + 文本高亮；`.tree-detail-row:hover` 同理；`.is-selected` 持久选中背景 | 依赖 egui 默认 `CollapsingHeader`/`Label` hover 与点击行为；无 `.is-selected`；触发器/存储过程 label 设为 PointingHand 光标 | 🟡 |
| SB-177 | 右侧计数样式 | `.tree-count` 右对齐（`margin-left:auto`），10px 弱文本 | 计数嵌入标题括号字符串；无右对齐单独绘制（egui CollapsingHeader 标题为单段文本） | 🟡 |
| SB-178 | 触发器摘要/禁用标签 | 只显示名称，禁用时追加 `禁用` 标签 | 显示 `timing + events` 摘要（如 `AFTER INSERT`）+ 名称；无禁用状态（模型缺失） | 🟡 |

---

## 10. 汇总：差异优先级建议

### P0（影响核心可用性 / 已知交互错误）

1. **修复双击连接跳顶**（SB-20/SB-21）：去除按 `last_used` 的动态排序，参考项目按连接名称（或稳定顺序）排序；或在保留最近使用排序仅用于其它入口、但侧栏树不动态重排。同步确认 `create_tab` 中的 `mark_used` 不改变树顺序。
2. **连接点击语义**（SB-40~SB-42）：参考项目单击展开/延迟收起、双击新建空白查询；Rust 当前双击会先触发收起/展开切换，且新建的是带默认 SELECT 模板的标签并立即写入 `last_used`、同步加载元数据造成卡顿。建议：
   - 双击不触发展开状态切换（引入类似参考的延迟收起，或忽略 `double_clicked` 前的单击切换）；
   - 双击新建查询是否保持默认模板 SQL 可按产品决定，但需要和参考对齐或明确为有意差异；
   - `create_tab` 不要在 UI 线程同步执行服务器元数据全量加载（SB-60/SB-70）。
3. **树数据加载架构**（SB-60/SB-63/SB-64/SB-70~SB-77）：为树引入独立的按连接加载/刷新机制与状态（至少 `opening/ready/error` + 按数据库懒加载/按表懒加载子对象），避免展开无响应、刷新全库阻塞、无法局部刷新；SQLite `显示系统对象` 开关当前无效（SB-83）需修复或禁用。
4. **搜索功能补全**（SB-06/SB-07）：当前搜索只过滤连接名/目标/分组，不搜表/视图/数据库，也不过树内对象；参考项目搜索是树的主导航能力。

### P1（功能对齐缺口，建议排期）

5. **连接右键菜单对齐**：
   - 补 `对象搜索…`、`断开连接`（若 Rust 建立会话模型后）、`编辑连接`（含 SQLite）、`移到未分组`；
   - 删除连接补确认并明确标签处置（Rust 当前直接关标签 vs 参考保留 snapshot 标签）；
   - 复制连接改为弹窗确认而非立即创建（或明确保留差异）；
   - 新建表/视图/存储过程/函数的入口位置对齐参考（数据库/文件夹菜单为主）。
6. **数据库节点交互与模型**（SB-100~SB-107）：补 `DatabaseInfo` 的 accessible/state/mirroring 信息；支持点击数据库名切换当前库；补数据库右键菜单（设为当前库、新建查询、对象搜索、新建表、刷新此库、复制库名）；补加载中/不可访问态。
7. **分组树**（SB-22~SB-30）：支持 `/` 多级分组、未分组头、计数含子组、分组改名/删除、拖拽移出分组、稳定排序；若保留扁平分组则需在 UI 上明确与参考差异。
8. **表子对象交互**（SB-130~SB-142）：补表子对象懒加载/局部刷新；约束文件夹合并展示（或明确 Rust 的分组设计）；索引/约束/触发器点击查看 SQL、触发器启用/禁用（MSSQL）、明细复制名称；表子对象文件夹右键新建模板入口。
9. **树键盘导航与选中态**（SB-112/SB-115）：补树级方向键/Home/End/Enter 导航与当前行高亮选中（与对象搜索/详情联动）。
10. **树内空态与状态文案**（SB-04/SB-05/SB-09/SB-10、4.2 文案表）：补无连接空态、文案统一、加载/错误/未连接状态、连接状态点 tooltip。
11. **Agent 节点**（SB-150~SB-158）：把 Agent 从连接右键模态提升为 MSSQL 树内折叠节点（或至少对齐状态/自动刷新/右键操作/多服务器与确认行为）。

### P2（视觉与细节补齐）

12. 连接行视觉细节：独立展开箭头、悬停删除按钮、环境三态徽标、只读标记、serverName/database 副标题、状态点四态与 tooltip。
13. 树节点图标、缩进、右侧计数对齐、当前库/系统库/不可访问库样式、hover/选中样式。
14. 对象/文件夹 200 条分页与“显示更多（剩余 N）”、搜索时的自动展开/懒加载、`Esc`/占位文案等细节对齐。

---

## 11. 逐项验收检查表（建议）

- [ ] 双击连接后：连接位置不动、滚动位置不动、展开状态不变、新建标签（类型/SQL 初始内容按定稿）、不阻塞 UI。
- [ ] 单击已展开连接：行为与参考一致（延迟收起或明确不收起）；展开/收起不依赖重新建连。
- [ ] 新建服务器连接后：展开连接能看到“连接中→已连接/失败”状态与真实对象树（不出现“对象树待接入”占位）。
- [ ] 进入侧栏时连接列表默认收起；手动展开后能逐库出现表/视图/存储过程；展开已缓存库会刷新；其他库点击按需加载。
- [ ] 搜索关键字：能搜到连接名/地址/分组/方言、数据库名、对象名；在树中自动展开并过滤对象，文件夹计数为过滤后数量；无结果显示统一空态。
- [ ] 无连接时显示插头空态与“新建第一个连接”。
- [ ] 头部导入导出菜单：导出单连接、导出全部、导入；无连接时对应项禁用。
- [ ] 连接右键：编辑连接（含 SQLite）、复制连接弹窗预填副本、查询、对象搜索…、刷新对象树（未就绪禁用）、新建表…、导出数据库…、断开连接、移到未分组（禁用条件）、删除连接（确认后保留标签/快照策略）。
- [ ] 分组树：`A/B/C` 嵌套、按 `zh-CN` 排序、计数含子组、未分组头显隐正确、右键改名（禁止 `/`、含子组同步）/删除（连接移到未分组）、拖拽到组/未分组。
- [ ] 数据库节点：当前/系统/不可访问样式与状态文案、点击切库、右键 8 项菜单（禁用规则）、刷新此库与展开重载差异。
- [ ] 表/视图/存储过程：单击表行复用空白活动标签/新建标签且不自动执行、双击表行开表数据页 200 行、视图/过程单击开定义标签、400ms 去重、200 条分页、键盘导航与选中态。
- [ ] 表子对象：展开表箭头按需加载约束/触发器/索引 + loading 文案；三个文件夹默认展开；点击明细看 SQL；触发器启停（MSSQL）；子对象文件夹右键新建/刷新/结构详情/复制名称。
- [ ] 系统对象开关：按连接独立；MySQL/MSSQL 切换后清缓存异步重载；SQLite 打开后能看到/隐藏 sqlite_* 系统对象；非支持方言禁用提示。
- [ ] Agent：MSSQL 连接展开后出现 Agent 节点；作业列表懒加载/加载中/错误/空态；默认收起；30s 自动刷新；作业行状态/标签/tooltip；单击选中双击详情；右键启停/启禁用（多服务器与确认）；与标签高亮联动。
- [ ] 展开状态：连接/组/数据库/schema/文件夹/表子对象跨重启行为与参考一致（extras 不持久化，重启后可重新懒加载）。
- [ ] 视觉：图标、缩进、计数右对齐、状态点、环境徽标、悬停删除、当前库/系统库/不可访问库样式、空态文案全部对齐。

---

## 12. 已知限制 / 待确认项

1. Rust 早期未实现 MySQL/MSSQL 的标签级长连接/断开连接概念；§13 已补上 `QueryTab.session: Option<Arc<dyn Session>>` 的断开/按需重连、资源管理器树会话与连接状态点四态。参考的“非活动连接右键先激活标签”等更细的会话激活语义仍以现有标签会话模型为准。
2. 参考项目支持 Percona / MariaDB 方言（连接弹窗、树中数据库层判断包含这两种），Rust 当前只有 SQLite / MySQL / MSSQL 三种 `ConnectionKind`，本文按现有三种方言对照，未把 Percona/MariaDB 作为待实现项展开。
3. Rust 的 `AgentJob` 解析结构字段（是否含 `multiServer`、`running`、`lastRunAt` 等）需对照 `metadata.rs`/`app.rs` 中 `mssql_agent_jobs_sql` 与 `parse_agent_jobs` 再确认菜单禁用规则的实现成本；本文按当前已读到的窗口行为记录差异。
4. 本文行号基于 2026-12-16 工作区（含未提交改动）的 `app.rs` / `metadata.rs`，后续重构后请以函数名为准。


---

## 13. 本轮对齐实现记录（2026-12-16）

> 实现主要位于新建的 `crates/dbcraft-app/src/app/sidebar.rs`（左侧树渲染、连接树异步任务、菜单/弹窗）以及 `app.rs`、`metadata.rs`、`crates/dbcraft-storage/src/connections.rs`。原有 `app.rs` 中旧版侧栏函数已移除。

### 13.1 已补上的缺失项

| 对应条目 | 实现内容 |
|---|---|
| SB-04 / SB-05 / SB-09 / SB-10 | 侧栏无连接空态（插头图标 + “还没有连接” + “新建第一个连接”）；搜索占位含“作业”；Enter 需活动连接（无连接时提示“请先选择一个连接”）；Esc 清空保留 |
| SB-06 / SB-07 / SB-08 | 搜索匹配连接名/分组/方言/目标/数据库以及已加载元数据中的数据库、表、视图、例程、Agent 作业名；树内按关键字过滤对象、计数显示过滤后数量；搜索时数据库/分组/MSSQL schema 默认展开；无结果“没有匹配的连接或对象” |
| SB-20 / SB-21 | 去掉 `last_used` 动态排序，连接按名称（不区分大小写，再按 id）稳定排序；分组/未分组连接同样排序，修复双击连接后跳顶问题 |
| SB-22 ~ SB-30 | 实现 `/` 多级分组树、未分组组头、含子组计数、`zh-CN` 等价名称排序、行内重命名（Enter 提交 / Esc 取消 / blur 取消，禁止 `/`）、删除分组确认并移到未分组、连接拖拽到命名分组/连接/未分组组头 |
| SB-02 / SB-03 / SB-01 | 头部 `+` 直接打开新建连接弹窗（默认 MySQL）；导入/导出菜单改为 `导出连接配置…`（弹出连接选择器，按连接导出）、`导出全部连接`、`导入连接…`，无连接时禁用导出项；存储层新增 `export_connection_json` 与 `ConnectionExport.environment` |
| SB-31 ~ SB-39 | 连接行重做：独立 18px 展开按钮、hover 删除 `×` 按钮、四态状态点（就绪绿/连接中黄/失败红/未连接灰，就绪带淡光晕）、三态环境徽标（开发/测试/生产）、副标题按方言 + 文件名/当前库、活动或浏览连接高亮、行 tooltip |
| SB-40 ~ SB-44 | 双击连接 = 新建空白查询标签；单击已展开连接延迟 250ms 收起（双击取消）；独立箭头立即展开/收起；展开触发异步连接/刷新；删除按钮进入确认弹窗 |
| SB-50 ~ SB-54 | 新保存连接不再自动建标签/打开树；编辑连接（含 SQLite）关闭旧树会话；复制连接打开预填弹窗而非立即创建；删除连接加确认并保留原标签会话（关闭后不可重连）；SQLite 同路径重新保存会重置树状态 |
| SB-60 ~ SB-64 | 每个连接维护 `ConnectionTreeState`（Idle/Opening/Ready/Error、session、message、系统对象开关、数据库 loading、选中/展开状态），展开连接在后台线程建连并加载元数据；展开时缓存刷新；重新展开已就绪连接触发后台刷新；提供“正在连接… / 连接失败：… / 未连接 / 正在加载对象…”状态 |
| SB-70 ~ SB-77 | 连接右键“刷新对象树”走后台重载；数据库右键“刷新此库对象”、文件夹展开刷新、表子对象文件夹“刷新此项”、对象右键“刷新对象”均已接入（当前均通过后台重载连接元数据并保留 loading 标记）；刷新全部仍走现有 `refresh_all_objects` |
| SB-80 ~ SB-84 | “显示系统对象”改为每个连接独立状态；支持 SQLite（`Metadata::load_with_system` 可按开关包含 `sqlite_*` 对象/触发器）与 MSSQL；切换后后台重载该连接；非支持方言禁用并提示；MySQL/MSSQL 系统库在开启后显示并标记“系统” |
| SB-90 ~ SB-99 | 对象树改为文档式层级：连接 → 数据库 → `表/视图/存储过程` 文件夹 →（MSSQL schema 分组）→ 对象；空文件夹仍渲染且显示 0；MSSQL schema 分组移到文件夹内部；SQLite 隐藏存储过程文件夹；对象/文件夹/数据库改用自绘图标与行样式 |
| SB-100 ~ SB-107 | 数据库行支持当前/系统标签与状态文本、点击箭头折叠、点击库名设为当前库/展开、数据库完整右键菜单（设为当前库/新建查询/在数据库中搜索…/新建表/新建视图/导出数据库/刷新此库对象/复制数据库名）、加载中提示、拖拽连接移入组 |
| SB-110 ~ SB-116 | 表/视图/存储过程行支持选中态、图标、hover 提示、表行箭头展开子对象；文件夹 200 条分页与“显示更多（剩余 N）”；树对象/明细/数据库/Agent 作业行支持 ↑/↓/Home/End/Enter 键盘导航与滚动到可见 |
| SB-120 ~ SB-126 | 单击表行复用当前同连接普通标签填入预览 SQL（不自动执行，保留原空白标签/覆盖行为按参考）；无可用活动标签时新建标签但不自动执行；双击表打开表数据页；视图/存储过程单击/双击 400ms 去重打开定义标签；表/视图/存储过程/触发器查看 SQL |
| SB-130 ~ SB-142 | 表展开为 `约束 / 触发器 / 索引` 文件夹（加“列”文件夹作为 Rust 既有能力保留）：外键/CHECK/主键唯一约束行、索引行、触发器行（含 MSSQL 禁用标记与启用/禁用切换）；点击明细查看 SQL；明细右键查看 SQL/编辑/删除/复制；子对象文件夹右键新建模板/刷新此项/表结构详情/复制名称；表结构详情弹窗展示列/索引/外键/CHECK/触发器 |
| SB-150 ~ SB-158 | MSSQL 连接展开后树内渲染 `SQL Server Agent → 作业` 节点：按需后台加载、加载中/失败/空态、30 秒自动刷新、启用状态点与禁用标签、单击选中/双击打开作业详情模态窗、右键打开详情/启动/停止/启用/禁用/复制名称，停止/禁用带确认弹窗 |
| SB-160 ~ SB-164 | 连接/分组/数据库/schema/文件夹折叠持久化沿用 `collapsed_tree_nodes`；表展开、列展开、表子对象文件夹折叠、行选中存放在连接树状态（表子对象折叠与选中按参考不跨重启）；侧栏连接/分组排序与名称持久化稳定 |
| 右键菜单 | 连接、表/视图、存储过程/函数、数据库、文件夹、schema、表子对象文件夹、明细、Agent 作业菜单均按参考列表补齐（保留少量 Rust 既有条目：重命名/分组/导出用户与权限/复制地址/测试连接/复制限定名等） |
| 其他 | 复制连接弹窗禁止 SQLite 同路径被当成“打开已有连接”而覆盖；编辑连接弹窗增加“环境”三态选择；DDL 复制菜单；表格/视图/例程/触发器“复制 DDL”；`QueryTab.session` 改为 `Option<Arc<dyn Session>>`，断开连接后下次执行/事务/表编辑按需重连 |

### 13.2 第二轮对齐（同日补充）

| 对应条目 | 本轮实现内容 |
|---|---|
| 按数据库懒加载 | `Metadata` 新增 `load_mysql_databases` / `load_mysql_database` / `load_mssql_databases` / `load_mssql_database` 与 `merge_database_objects`：展开服务器连接只加载数据库列表与当前库对象，其他库在展开行、搜索自动展开或右键刷新时按数据库后台加载并合并；`loaded_databases` 记录已加载库，展开已加载库触发单库重载；多个库可并发加载，全量刷新代次淘汰过期结果 |
| 搜索自动加载 | 搜索时默认展开可访问数据库，`render_database` 的按需加载会自动为尚未加载的库启动后台任务（与参考 `ObjectTree` 搜索 effect 对齐） |
| 数据库状态模型与展示 | `DatabaseInfo` 对齐参考结构：`accessible = state ⋈ ONLINE && HAS_DBACCESS`、`state`（online/restoring/recovering/recovery_pending/suspect/emergency/offline/copying/offline_secondary，含参考中文标签）、`read_only = is_read_only ⋈ is_in_standby`、镜像角色/状态/安全级别/伙伴/见证/见证状态（独立 best-effort 查询，失败不影响库列表），另保留可用性组/同步状态提示；MSSQL 数据库列表条件改为“当前库 ⋈ 可访问 ⋈ 非 ONLINE”，按名称排序并始终包含系统库；树中状态紧跟数据库名显示为彩色 `(状态)`（镜像 accent、warning/error 分级，普通 online 不显示），右侧仅保留“当前/系统”，tooltip 按参考输出状态（含原始 state_desc）、镜像角色/同步/安全级别/伙伴/见证与不可访问提示；系统库弱化并默认收起，不可访问库禁用 |
| 图标与连接行视觉 | 树图标按参考 Lucide 24 网格重绘：Database 圆柱、Folder 圆角文件夹、Table2 圆角表格、Eye 眼睛、FileCode2 脚本文件、Play 圆角三角；描边/尺寸/颜色对齐参考（图标跟随行文字色，文件夹粉细弱化，Agent 启用点绿色）；连接行补齐参考的方言色圆点 + 内嵌色条，文字起始位置与参考接近 |
| 键盘导航范围 | 导航列表补齐连接行、分组头（含未分组）、表/视图/存储过程文件夹、MSSQL schema 行与数据库行；连接/分组/文件夹/schema/database 同时支持选中高亮；Enter 对连接/分组/文件夹/schema 切换折叠（连接展开时触发后台加载），连接行选中后回车不再只能靠鼠标展开 |
| Agent 作业字段/详情 | `AgentJob` 增加 `multi_server`（MSX/多目标服务器）、`last_run_at`、`running`，SQL 通过 `sysjobservers`、`sysjobactivity` + `agent_datetime` 读取；树行显示“运行中”/“禁用”与 tooltip 字段；`OpenAgentJob` 改为打开独立 `作业 · name` 页签，展示状态/运行中/目标服务器/上次运行/描述、启动/停止/启用/禁用/复制脚本/刷新作业/刷新历史及最近历史，停止/禁用仍走确认弹窗；旧模态窗口保留并同步展示新字段 |
| 表设计页签 | 新增 `表设计 · name` 页签（`TableDesignTabState` + `show_table_design_tab`），展示列/索引/外键/CHECK/触发器结构总览，提供添加列、编辑列属性、删除列、重命名表、新建索引/外键/检查约束/触发器、表注释、编辑视图定义、刷新结构入口；双击列直接打开编辑列弹窗、MSSQL 双击触发器切换启禁用；只读连接禁用编辑入口 |
| 只读连接 / serverName | `ConnectionProfile`、导出 JSON、连接草稿（新建/编辑/复制）增加 `read_only`、`server_name`、`show_system_objects`；连接弹窗增加“服务器显示名（可选）”与“只读连接”选项；树副标题显示 `serverName · 只读`，tooltip 说明；只读连接通过 `ReadOnlySession` 包装器在执行层拒绝非只读首关键字语句（允许 `SELECT/WITH/SHOW/DESCRIBE/EXPLAIN/VALUES/TABLE` 及内部 `USE`，拒绝实际执行计划与写入批次），表数据页禁用内联编辑并显示只读提示，树内新建/编辑/删除/启停等写操作在 `handle_tree_action` 入口统一拦截 |
| SQLite 打开文件 | `open_sqlite_path` 不再自动创建查询标签，仅保存/复用连接并提示双击打开对象树、右键“查询”创建标签 |
| 系统对象开关持久化 | 每连接系统对象开关写入 `ConnectionProfile.show_system_objects` 并随连接保存/导出；展开树时用连接自身设置初始化，全局设置只作默认值 |
| 表子对象按需加载 | 新增 `TableExtras` 与 `Metadata::load_sqlite_table_extras` / `load_mysql_table_extras` / `load_mssql_table_extras`、`apply_table_extras`：数据库加载只带表/视图/列；表行箭头展开时后台按表请求约束（外键/CHECK/主键唯一）、触发器与索引，展开期间显示“正在加载表子对象…”，失败显示错误并可在右键“刷新此项”或重试；数据库/系统对象刷新时清理对应已加载表子对象缓存；表设计页签打开/刷新也按表加载子对象 |
| 数据层测试 | 新增 `lazy_mysql_database_loading_lists_then_merges_one_database`、`lazy_mssql_database_loading_reports_inaccessible_state`、`lazy_sqlite_loader_defers_table_extras_until_requested`、只读语句分类与 `ReadOnlySession` 拦截、表编辑/写操作拦截、连接导出字段往返等测试 |

### 13.3 仍保留的差异 / 后续可继续对齐

| 项 | 当前实现与参考的差别 |
|---|---|
| 列元数据加载时机 | 表子对象（约束/触发器/索引）已按表懒加载；列元数据仍随数据库对象一起加载（供树中“列”文件夹、表数据页与 SQL 补全使用），未拆成表数据页/补全的独立按表查询 |
| 表设计内联编辑 | 已有独立表设计页签承载结构总览与全部编辑入口，但具体字段/约束编辑仍打开既有列、索引、外键、CHECK、触发器弹窗，而非参考页签内的内联表单；保存后元数据刷新依赖既有弹窗逻辑与“刷新结构” |
| 键盘导航按键 | 已支持 ↑/↓/Home/End/Enter 与选中高亮；参考还支持 ←/→（折叠/展开/跳父级或子级）与空格触发，本实现尚未补这两个方向键及层级深度导航 |
| 非树入口仍走全量加载 | 树内展开/刷新已按库/按表懒加载，但工具栏“刷新全部连接与对象树”、`refresh_metadata`/`refresh_metadata_with_system` 以及建标签时元数据缺失的兜底仍调用 `Metadata::load_mysql/load_mssql` 全量加载；MySQL 全量路径仍按 `include_system` 过滤数据库列表，可能让系统库在树外刷新后短暂消失，直到下一次树刷新按懒加载重载 |
| 表数据页只读展示 | 只读连接下禁用内联编辑并显示提示；树内写操作与查询执行层已拦截，弹窗型编辑入口已按树 action 拦截，但尚未把所有弹窗内的按钮/输入逐项置灰 |
| DDL 复制与未展开表 | 未展开表的“复制 DDL”在索引/触发器子对象尚未按需加载时只包含列/列注释等已加载信息；表设计页签与展开表行会先加载完整子对象 |
| 搜索与元数据范围 | 树搜索和对象搜索依赖已加载到本地 `Metadata` 的对象；虽然搜索会自动触发未加载数据库加载，但“对象搜索”窗口的跨库定义搜索对未加载库仍要等对应库加载完成后才能查到对象 |
