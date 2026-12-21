# MSSQL Agent 作业创建 / 修改 UI 设计（参考 SSMS）

| 项目 | 内容 |
|---|---|
| 文档状态 | 设计定稿，按本文生成测试并实现 |
| 参考实现 | SSMS「New Job / Job Properties」：General / Steps / Schedules / Alerts / Notifications / Targets 六个属性页及 Job Step Properties、Job Schedule Properties 子对话框 |
| 当前实现 | `crates/dbcraft-app/src/agent_job.rs`（纯数据模型、校验、方言 SQL、测试）、`crates/dbcraft-app/src/app/agent_job_ui.rs`（egui 对话框）、`crates/dbcraft-app/src/app.rs`、`crates/dbcraft-app/src/app/sidebar.rs` |
| 创建日期 | 2026-12-21 |
| 关联入口 | `docs/ARCHITECTURE.md`、`docs/PROGRESS.md`、`prd/EXECUTION_PLAN_DESIGN.md`（文档 / 测试用例写法参考） |
| 读者 | 产品、研发、测试 |

> 本文覆盖 **SQL Server Agent 作业的新建 / 修改 / 作业日志查看**。侧栏作业列表的启动、停止、启用、禁用、生成创建脚本与「创建作业示例」保持兼容；旧「作业详情」标签及右键「打开详情」已移除，历史日志改由「查看作业日志…」模态窗口提供（见 §4.7）。

---

## 0. 一句话方案

在 MSSQL 连接的对象树「SQL Server Agent / 作业」上下文菜单、作业右键菜单提供 **新建作业… / 编辑作业… / 查看作业日志…** 入口；双击作业行直接打开编辑窗口。编辑窗口沿用「设置」模态框的视觉与交互：左侧扁平导航「常规 / 步骤 / 计划 / 警报 / 通知 / 目标」，右侧分组卡片属性页，底部 SQL 预览与「取消 / 复制脚本 / 创建或保存」。新建走 SSMS 风格的 `sp_add_job` + `sp_add_jobstep` + `sp_add_jobschedule` + `sp_add_jobserver` 事务脚本；修改按原作业解析 `@jobId`，用 `sp_update_job` + `sp_update_jobstep` / `sp_add_jobstep` / `sp_delete_jobstep` + `sp_detach_schedule` / `sp_add_jobschedule` + `sp_delete_jobserver` / `sp_add_jobserver` 在单个事务中提交，失败整体回滚并保留草稿。日志查看使用独立的模态窗口展示 `msdb.dbo.sysjobhistory`（最近 200 条）。

---

## 1. 背景、目标与范围

### 1.1 用户问题

现有 DBCraft 已能列出 MSSQL Agent 作业、启停 / 启用 / 禁用、把已有作业反向脚本化成 SSMS 风格 CREATE SQL，也能打开一个固定示例脚本，但还不能在应用内：

- 通过表单 **新建** 一个可运行的作业（名称、描述、步骤、计划、通知、目标服务器）；
- 通过表单 **修改** 已有作业（含改名、改步骤、改计划、改通知、改目标），而不必手工编写 `sp_update_job*` 脚本；
- 在保存前看到将要执行的 SQL 并复制脚本。

### 1.2 本轮目标

1. 新建入口：对象树 `SQL Server Agent` 节点右键、`作业` 文件夹右键的「新建作业…」打开新建作业窗口；保留原「创建作业示例…」入口。
2. 修改入口：双击作业行、作业行右键「编辑作业…」；打开时读取 `msdb` 中的作业定义、步骤、计划、已关联警报与目标服务器并预填。
3. 日志入口：`SQL Server Agent` 节点右键、`作业` 文件夹右键「查看作业日志…」打开全部作业日志；作业行右键「查看作业日志…」打开该作业的日志；独立模态窗口展示运行时间、作业、步骤、状态与消息。
4. 六页属性窗口（参考「设置」模态框样式：左侧扁平导航 + 右侧分组卡片内容 + 底部操作条），逐页覆盖 SSMS 对应页的关键字段：
   - 常规：名称、已启用、描述、类别、所有者；
   - 步骤：左侧列表 / 操作区，右侧基本与高级属性（同上移 / 下移调整顺序、成功/失败跳转、重试、输出文件等）；
   - 计划：左侧计划列表 / 操作区，右侧分组卡片（基本信息、安排方式、重复频率、每日频率、持续时间）与实时摘要；
   - 警报：只读展示已关联的 Agent 警报（见 §4.4）；
   - 通知：事件日志、电子邮件 / 寻呼 / 网络发送及操作员、作业完成自动删除；
   - 目标：本地服务器 / 多台服务器（MSX 目标列表）。
5. 保存前实时生成方言 SQL 预览；底部「复制脚本」复制当前脚本；主按钮「创建」/「保存」在连接上执行事务脚本，成功后刷新 Agent 作业列表并关闭窗口。
6. 校验失败时切换到出错页面、在窗口内展示错误并保留全部草稿；数据库执行失败同样保留草稿并显示错误。
7. 移除旧作业详情标签及相关代码（`AgentJobTabState`、`open_agent_job_tab`、`show_agent_detail_tab`、`TreeAction::OpenAgentJob` 等），不再保留「打开详情」入口。
8. 为上述行为补齐纯逻辑单测与 egui 交互测试（§9），全部由 `cargo test -p dbcraft-app` 覆盖。

### 1.3 非目标 / 本轮限制

- **警报页只读**：展示已关联警报（名称 / 严重性 / 消息号），不在作业窗口内新建、编辑、删除 Agent 警报；新建作业时该页为空列表并显示说明。
- **共享计划的去重复用暂不做**：修改作业时对原计划执行 `sp_detach_schedule ... @delete_unused_schedule = 1` 再重新 `sp_add_jobschedule`；未关联其他作业的旧计划会被清理，共享给其他作业的计划仅解除关联。
- 不提供多选批量操作、不提供通知操作员的远程注册 / 选择器（操作员名使用文本框）。
- 步骤 / 通知中的可选字段（数据库用户名、代理、输出文件、附加参数、所有者、操作员）留空时在创建 / 更新脚本中省略；由于 `sp_update_job*` 的省略语义，编辑时清空这些可选字段不会主动覆盖服务器上的旧值（可随后在 SSMS 中清除），其余字段均完整更新。
- 不引入新的后台线程任务：保存与编辑加载沿用现有同步 `connect_mssql_admin` 模式（与新建表 / 索引对话框一致）；作业列表刷新沿用 `load_agent_jobs_async`。
- 不修改 `SQL Server Agent` 服务本身、不管理操作员 / 警报 / 代理账号。
- MariaDB、MySQL、SQLite 不显示该入口（Agent 仅 MSSQL）。

---

## 2. 入口与交互流程

| 入口 | 位置 | 行为 |
|---|---|---|
| 新建作业… | `SQL Server Agent` 节点右键；`作业` 文件夹右键 | 打开新建模式窗口，默认停在「常规」页，`已启用 = true`，类别 `[Uncategorized (Local)]`，目标 `(local)` |
| 编辑作业… | 双击作业行；作业行右键 | 读取 `sysjobs` / `sysjobsteps` / `sysschedules` / `sysjobservers` / `sysalerts` 预填并打开编辑模式窗口，默认停在「常规」页 |
| 查看作业日志… | `SQL Server Agent` 节点右键；`作业` 文件夹右键；作业行右键 | 打开「作业日志」模态窗口，读取 `msdb.dbo.sysjobhistory` 最近 200 条；节点 / 文件夹入口显示全部作业，作业行入口仅显示该作业（按 `sysjobs.name` 过滤） |
| 创建作业示例… | `SQL Server Agent` / `作业` 右键（保留现有演示脚本能力） | 在新查询标签打开固定 SSMS 风格示例 SQL，不自动执行（原行为） |
| 生成创建 SQL… | 作业行右键（保留现有能力） | 读取作业反向生成 `CREATE` 脚本并打开新查询标签 |

**打开 / 关闭规则**

- 同一时间只保留一个作业编辑窗口（再次触发入口时替换当前草稿并回到常规页）。
- 窗口标题：新建为「新建作业」，编辑为「编辑作业 · 原作业名」；副标题显示 `连接名 · SQL Server Agent`。
- 取消 / 右上角关闭 / Esc / 点击遮罩关闭（`Modal::should_close`）直接丢弃草稿，不写数据库，状态栏不报错。
- 新建 / 保存成功：关闭窗口，状态栏显示「已创建作业「名称」」或「已更新作业「名称」」，并触发 `load_agent_jobs_async` 刷新对象树作业列表。
- 编辑时改名为新名称：状态栏与后续刷新使用新名称。
- 没有 MSSQL 连接密码配置或读取失败：不打开窗口（编辑入口），在状态栏显示 `打开作业「名称」失败：...`。新建入口只要求连接存在且类型为 MSSQL。
- 日志窗口打开时立即同步读取日志；读取失败（如缺少密码）仍打开窗口并在窗口顶部显示 `读取作业日志失败：...`，可点击「刷新」重试；关闭 / 点击遮罩 / Esc 关闭，不写数据库。日志窗口同时保留旧作业详情标签已有的启停 / 启用 / 禁用右键菜单能力，不再创建作业详情标签。

---

## 3. 窗口布局与全局行为

```text
┌─ 新建作业 / 编辑作业 · name ────────────────────────────────────────────── [×] ┐
│ 连接名 · SQL Server Agent                                                      │
├──────────────┬────────────────────────────────────────────────────────────────┤
│ 常规         │  页面标题 + 分组卡片属性（右侧内容纵向滚动）                     │
│ 步骤         │  左：步骤列表 / 操作区    右：步骤属性卡片（基本 / 高级）        │
│ 计划         │  左：计划列表 / 操作区    右：摘要 + 分组卡片编辑区              │
│ 警报         │                                                                │
│ 通知         │                                                                │
│ 目标         │                                                                │
├──────────────┴────────────────────────────────────────────────────────────────┤
│ ▸ SQL 预览（实时，等宽字体，折叠区）                                            │
├───────────────────────────────────────────────────────────────────────────────┤
│ [取消]  [复制脚本]                                                 [创建 / 保存] │
└───────────────────────────────────────────────────────────────────────────────┘
```

- 模态框视觉参考「设置」窗口：14px 圆角与边框、顶部标题 / 副标题 / 关闭图标、固定高度主体、底部 1px 分隔线的操作条；主按钮使用强调色填充，取消 / 复制脚本使用普通按钮，不再使用一排自定义方框按钮。
- 左侧导航为 176px 宽的扁平导航项（34px 高，选中项左侧强调色竖条 + 弱背景，悬停高亮），固定六个入口：`常规`、`步骤`、`计划`、`警报`、`通知`、`目标`；当前页有选中高亮；切换页面不丢失任何已填写内容。
- 右侧页面内容独立纵向滚动（主体高度 540 px），错误 / 提示消息显示在标题下方并保持可见；步骤页与计划页采用左列表 + 右属性卡片的两栏布局。
- 数值 / 日期 / 时间字段采用对齐标签行与分组卡片（`基本信息`、`一次性执行`、`重复频率`、`每日频率`、`持续时间` 等），避免大量控件堆叠成一列难以阅读。
- SQL 预览位于主体下方、操作条上方，默认展开并随所有字段实时刷新：
  - 新建：调用创建脚本生成器；
  - 编辑：调用更新脚本生成器（始终包含完整更新语句，便于保存前核对）。
  - 预览生成失败（校验未通过）时在预览区显示「无法生成脚本：<原因>」，但仍允许点击主按钮触发同样的校验错误并跳到对应页。
- 主按钮：新建模式文案为「创建」，编辑模式为「保存」；仅在点击时执行，不在编辑字段时自动写库。
- 复制脚本：无论校验是否通过，只要 SQL 可生成就复制到剪贴板并提示「已复制创建脚本」/「已复制更新脚本」；不可生成时把原因写入错误条。
- 所有按钮、输入框使用可见中文标签，供键盘 / 辅助功能（AccessKit）读取与自动化测试点击（自定义扁平按钮 / 页签显式注册 `WidgetInfo` Button 角色）。

---

## 4. 各属性页规格

### 4.1 常规（General）

| 字段 | 控件 | 默认值（新建） | 说明 / 校验 |
|---|---|---|---|
| 名称 | 单行文本 | 空 | 必填（`trim` 后非空）；SQL 中用 `N'...'` 并双写单引号；编辑时修改即 `@new_name` |
| 已启用 | 复选框 | `true` | `@enabled = 1/0` |
| 描述 | 多行文本（3 行） | 空 | `@description = N'...'`，空串也显式写入 |
| 类别 | 单行文本 | `[Uncategorized (Local)]` | 留空按 `[Uncategorized (Local)]` 处理；脚本先 `IF NOT EXISTS ... sp_add_category` 再使用 |
| 所有者 | 单行文本 | 空 | 留空表示当前登录（创建脚本省略 `@owner_login_name`）；非空写入 `@owner_login_name = N'...'` |

编辑模式下预填 `sysjobs`（名称、启用、描述、类别、`SUSER_SNAME(owner_sid)` 或已保存所有者）。页面底部可显示作业 ID / 步骤数 / 计划数只读摘要。

### 4.2 步骤（Steps）

**列表区**

- 左侧卡片为步骤列表：顶部标题 / 计数与 `添加步骤`、`删除步骤`、`上移`、`下移`（扁平文字按钮）；未选中步骤时「删除步骤」禁用，选中首个时「上移」禁用，选中末个时「下移」禁用。
- `上移` / `下移`（参考 SSMS 调整步骤顺序）：与选中项相邻的步骤交换位置，选中状态跟随该步骤移动；随后按新顺序把全部步骤重新编号为 `step_id = 1..N`，并同步映射：
  - 起始步骤 `start_step_id` 跟随原步骤的新 ID；
  - 成功 / 失败动作 = 4（转到步骤）的 `on_success_step_id` / `on_fail_step_id` 跟随目标步骤的新 ID；
  - 编辑已有作业时按新编号与 `AgentJobOriginal.step_ids` 做差异（更新 / 新增 / 删除步骤），因此重排步骤可以被正确保存。
- 列表卡片每行两行文本：第一行 `step_id · 步骤名称`，第二行子系统与成功 / 失败动作摘要；悬停显示命令首行；当前选中行使用强调色背景与左侧竖条；点击切换选择。列表下方为 `起始步骤` 下拉。
- 空列表显示「尚未添加步骤。作业可以只有计划而没有步骤，但执行前请至少添加一个步骤。」。

**步骤编辑区**（选中或刚添加的步骤时显示，参考 SSMS Job Step Properties 两页）

子页签：`基本` / `高级`。

- 基本：
  - 步骤名称（单行，必填，同一作业内不可重名，忽略大小写比较）；
  - 类型（下拉）：`TSQL`（默认，Transact-SQL）、`CmdExec`、`PowerShell`、`SSIS`、`SQLCMD`；
  - 数据库（单行，默认 `master`，为空时创建 / 更新脚本省略 `@database_name`）；
  - 运行身份（代理名，单行，可空；写入 `@proxy_name`）；
  - 数据库用户名（单行，可空；写入 `@database_user_name`）；
  - 命令（多行等宽，必填 `trim` 后非空；写入 `@command = N'...'`）。
- 高级：
  - 成功时操作 / 失败时操作（下拉，值映射）：`1` 退出作业并报告成功、`2` 退出作业并报告失败、`3` 转到下一步、`4` 转到步骤；
  - 当动作 = `4` 时显示「转到步骤」下拉（列出其他步骤），写入 `@on_success_step_id` / `@on_fail_step_id`；动作不是 `4` 时 ID 归零；
  - 重试次数（默认 0，`>= 0`）、重试间隔（分钟，默认 0，`>= 0`）；
  - 操作系统运行优先级（默认 0，`-20..=20` 取值可输入，`@os_run_priority`）；
  - 输出文件（单行，可空，`@output_file_name`）；
  - 命令执行成功代码（默认 0，`@cmdexec_success_code`）；
  - 附加参数（单行，可空，`@additional_parameters`）。

**步骤 ID 与默认值**

- 新建作业：添加步骤时按当前最大 `step_id + 1` 分配（初始为 1）；默认步骤名称取未被占用的 `步骤 N`（N 从 1 递增）；`subsystem = TSQL`、`database_name = master`、成功动作 1 / 失败动作 2 / 重试 0 / 标志 0。
- 编辑作业：保留加载到的 `step_id`（即使存在空洞，如 1、3），新增步骤取 `max(已有步骤 ID) + 1`；加载时保留 `flags`、`additional_parameters`、`database_user_name`、`cmdexec_success_code` 等非 UI 字段原值。执行任意一次上移 / 下移后按上述规则重新编号为 1..N。
- 起始步骤：加载时取 `sysjobs.start_step_id`；若为 0 且存在步骤，UI 保存时使用首个步骤 ID。删除步骤若删除起始步骤，起始步骤回退为剩余首个步骤；删除全部后归 0。上移 / 下移时起始步骤跟随同一逻辑步骤的新 ID。
- 验证：存在步骤时 `start_step_id` 必须等于某个步骤 ID；动作 = 4 时目标步骤必须存在且不能指向自身；重试次数 / 间隔、步骤名称与命令按上述规则校验。

### 4.3 计划（Schedules）

**计划页布局**

- 两栏布局：左侧 248px 计划列表卡片（标题 / 计数、`添加计划`、`删除计划` 扁平按钮与计划卡片列表）；右侧为实时摘要卡片 + 分组卡片编辑区。
- 左侧计划卡片显示计划名称、启用状态圆点与频率摘要；选中卡片使用强调色背景与左侧竖条，悬停显示完整摘要；空列表显示「尚未创建计划」提示与「此作业没有计划。可添加计划使作业按计划自动运行。」。
- 右侧顶部摘要卡片显示计划名称、`已启用` / `已禁用` 状态与实时摘要文本 `摘要：<频率描述> · <起止日期>`；下方按分组卡片编辑：
  1. `基本信息`：`计划名称`、`已启用`、`安排方式`（重复执行 / 一次性）；
  2. 一次性模式：`一次性执行` 卡片显示 `发生日期`、`发生时间`；
  3. 重复执行：`重复频率` 卡片显示 `计划类型` 及对应频率参数；
  4. 日期型计划（4/8/16/32）：`每日频率` 卡片（执行时间或间隔 / 开始时间 / 结束时间）与 `持续时间` 卡片（开始日期 / 结束日期 / 无结束日期）；非日期型（64/128）仅显示提示说明。
- 页面顶部摘要文本随“安排方式 / 计划类型 / 每日频率 / 日期范围”实时更新。

**计划编辑区**（选中时显示，参考 SSMS Job Schedule Properties）

顶部显示实时摘要：`摘要：<频率描述> · 起始日期 ~ 结束日期`。

| 字段 | 控件 | 说明 |
|---|---|---|
| 计划名称 | 单行文本 | 必填，同一作业内不可重名（忽略大小写）；`@name` |
| 已启用 | 复选框 | `@enabled = 1/0` |
| 安排方式 | 单选（参考 SSMS Schedule type） | `重复执行`（Recurring，默认）/ `一次性`（One time）。选一次性时 `freq_type = 1`；选重复执行时切回 `每天(4)`，保留已填日期 / 时间 |
| 一次性发生日期 / 发生时间 | 单行文本（仅一次性） | 参考 SSMS One-time occurrence：`发生日期` 绑定 `active_start_date`（YYYYMMDD），`发生时间` 绑定 `active_start_time`（HHMMSS），格式示例 `20261221` / `020000` |
| 计划类型 | 下拉（仅重复执行） | `每天(4)`、`每周(8)`、`每月(16)`、`每月相对(32)`、`SQL Server Agent 启动时(64)`、`CPU 空闲时(128)`；「一次性」只通过上方安排方式选择，不再重复出现在此下拉 |
| 每天间隔（天） | 数字 | `freq_type = 4`：每 N 天（1..=365） |
| 每周 | 7 个复选框 + 反复出现（周） | `freq_type = 8`：周日=1、周一=2、周二=4、周三=8、周四=16、周五=32、周六=64（位掩码 `freq_interval`，至少选一天）；`反复出现（周）`：`freq_recurrence_factor >= 1` |
| 每月 | 每月第（日）+ 反复出现（月） | `freq_type = 16`：每月第 N 日（1..=31），`freq_recurrence_factor >= 1`（每 N 月） |
| 每月相对 | 两个下拉 + 反复出现（月） | `freq_type = 32`：第 `1/2/3/4/16`（第一/第二/第三/第四/最后一个）`freq_relative_interval`，星期/日 `freq_interval`：周日=1..周六=7、日=8、工作日=9、周末=10；`freq_recurrence_factor >= 1` |
| 每日频率 | 下拉（仅重复执行且为 4/8/16/32） | `只在指定时间一次(1)`、`每隔秒(2)`、`每隔分钟(4)`、`每隔小时(8)` |
| 执行时间 | 单行文本（每日频率 = 只在指定时间一次时显示） | 直接显示在「每日频率」下拉之后，标签 `执行时间`，绑定 `active_start_time`（HHMMSS，默认 `000000`），旁边提示 `（HHMMSS，例如 020000 表示 02:00:00）`；即 SSMS 的 Occurs once at 时间输入框 |
| 间隔 / 开始时间 / 结束时间 | 数字 + 两个单行文本（每日频率 ≠ 只在指定时间一次时显示） | `间隔` 绑定 `freq_subday_interval`（1..=999）；`开始时间` 绑定 `active_start_time`、`结束时间` 绑定 `active_end_time`（HHMMSS），即 SSMS 的 Occurs every ... starting at ... ending at ... 时间范围 |
| 持续时间 | 分组：开始日期、无结束日期复选框、结束日期 | 仅重复执行的 4/8/16/32 显示：`开始日期` YYYYMMDD 绑定 `active_start_date`（默认今天）；勾选 `无结束日期` 时 `active_end_date = 99991231` 且结束日期输入框禁用；取消勾选且原值为 99991231 时回填开始日期供修改 |

- 计划 SQL 字段完整写出：`@enabled`、`@freq_type`、`@freq_interval`、`@freq_subday_type`、`@freq_subday_interval`、`@freq_relative_interval`、`@freq_recurrence_factor`、`@active_start_date`、`@active_end_date`、`@active_start_time`、`@active_end_time`。
- 非日期类计划（64/128）隐藏每日频率与持续时间，仅提示由 SQL Server Agent 启动或 CPU 空闲触发；一次性（1）仅使用 `active_start_date` / `active_start_time`。
- 校验：一次性(1)/每天(4)/每周(8)/每月(16)/每月相对(32) 校验开始与结束范围：结束日期不得早于开始日期；同一天时结束时间不得早于开始时间（对有每日频率间隔的类型，即每日结束时间不得早于每日开始时间）。每日频率 ≠ 1 时还要求 `freq_subday_interval >= 1` 且每日结束时间必须严格晚于开始时间。
- 编辑模式加载 `sysschedules` 原始字段并格式化为 8 位日期 / 6 位时间（前导零）；保存时先解除旧计划（`sp_detach_schedule ... @delete_unused_schedule = 1`）再逐条 `sp_add_jobschedule`。

### 4.4 警报（Alerts）

- 只读列表：每条显示警报名称、严重性、消息号（来自 `msdb.dbo.sysalerts`，通过 `sysalerts.job_id` 关联到执行该警报响应的作业）。
- 无关联警报时显示：「此作业没有关联的警报。本窗口仅支持查看已关联警报；新增或修改警报请在 SSMS 的 SQL Server Agent 警报中完成。」。
- 编辑加载查询：`SELECT a.name, ISNULL(a.severity, 0), ISNULL(a.message_id, 0) FROM msdb.dbo.sysalerts a JOIN msdb.dbo.sysjobs j ON j.job_id = a.job_id WHERE j.name = N'...' ORDER BY a.name`（作业名单引号转义；`sysnotifications` 仅关联警报与操作员，没有 `job_id` 列）。
- 保存不修改警报。

### 4.5 通知（Notifications）

| 字段 | 控件 | 值映射 | 默认 |
|---|---|---|---|
| 写入 Windows 应用程序事件日志 | 下拉 | `0` 从不、`1` 作业成功时、`2` 作业失败时、`3` 作业完成时 → `@notify_level_eventlog` | `2`（失败时，与现有 SSMS 示例脚本一致） |
| 电子邮件 | 复选框 + 操作员文本框 + 情况下拉（同上 0..3） | 勾选后级别至少 1；写入 `@notify_level_email`、`@notify_email_operator_name` | 不勾选（0），操作员空 |
| 寻呼 | 同上 | `@notify_level_page`、`@notify_page_operator_name` | 不勾选（0） |
| 网络发送 | 同上 | `@notify_level_netsend`、`@notify_netsend_operator_name` | 不勾选（0） |
| 作业完成时自动删除 | 下拉 | `0` 从不、`1` 作业成功时、`2` 作业失败时、`3` 作业完成时 → `@delete_level` | `0` |

- 校验：各级别必须在 0..=3；级别 > 0 时对应操作员名必填（非空 `trim`）；不勾选时级别归 0、脚本省略操作员参数。
- 编辑模式加载 `sysjobs.notify_level_*`、`delete_level` 与 `sysoperators.name`（按 operator id 左连接）。

### 4.6 目标（Targets）

- 单选：`目标为本地服务器`（默认） / `目标为多台服务器（MSX）`。
- 本地模式：只读说明「将在本地服务器 (local) 上运行。」，保存 SQL 使用 `@server_name = N'(local)'`。
- 多服务器模式：服务器列表（每行名称 + `移除`按钮）+ 输入框 `服务器名称` + `添加目标` 按钮；名称去除首尾空白、忽略大小写去重、禁止空名；至少保留一个目标，否则验证失败。
- 编辑加载：从 `sysjobservers` 读取目标列表（`server_id = 0` 映射为 `(local)`，其余取 `msdb.sys.servers.name`）。数量 > 1（或包含非本地目标）时视为多服务器模式；初始化目标列表保留原名称。
- 更新脚本：仅当目标列表（忽略大小写、规范化 `(local)`）与原目标不同时，删除全部旧目标（`sp_delete_jobserver`）并添加全部新目标（`sp_add_jobserver`）；本地 ↔ 多服务器切换也按此处理。创建脚本始终按当前目标逐条 `sp_add_jobserver`。
- 更新时同时记录原始目标列表（`AgentJobOriginal.targets`）用于差异比较；编辑新增目标默认空输入。

### 4.7 作业日志（Job History / Logs）

**入口与加载**

- `SQL Server Agent` 节点右键、`作业` 文件夹右键：`查看作业日志…`（`TreeAction::ViewAgentLogs(connection_id, None)`）；作业行右键：`查看作业日志…`（`TreeAction::ViewAgentLogs(connection_id, Some(job_name))`）。
- 查询（`mssql_agent_job_logs_sql(job)`）：按作业名可选过滤，最多最近 200 条，字段包含作业名、运行日期、运行时间、步骤 ID / 名称、状态、消息：

```sql
SELECT TOP (200) j.name,
       CONVERT(varchar(8), h.run_date), h.run_time, h.step_id,
       ISNULL(h.step_name, N''), h.run_status, ISNULL(h.message, N'')
FROM msdb.dbo.sysjobhistory h
JOIN msdb.dbo.sysjobs j ON j.job_id = h.job_id
WHERE j.name = N'<job>'   -- 仅作业行入口包含此过滤
ORDER BY h.run_date DESC, h.run_time DESC, h.step_id DESC
```

- `AgentJobLogEntry` 将状态映射为 `失败(0)` / `成功(1)` / `重试(2)` / `已取消(3)` / `执行中(4)` / `未知`，时间格式化为 `YYYY-MM-DD HH:MM:SS`，步骤显示为 `step_id · step_name`。

**模态窗口**

- 参考「设置」模态框样式：标题 `作业日志`，副标题 `连接名 · SQL Server Agent · 最近 200 条` 或 `连接名 · 作业「name」 · 最近 200 条`；主体为表格式列表（运行时间 / 作业 / 步骤 / 状态 / 消息），默认每页最多 200 条并在内部滚动。
- 读取失败时顶部显示 `读取作业日志失败：<原因>`（如缺少连接密码），按钮 `刷新` 可重试；空结果时列表显示 `暂无作业日志记录。`。
- 状态列使用颜色区分（成功 / 失败 / 重试或取消 / 执行中）；长作业名、步骤与消息省略显示并提供完整悬停文本。
- 底部操作条：左侧 `刷新`，右侧强调色 `关闭`；关闭 / Esc / 点击遮罩关闭窗口，不写数据库。

---

## 5. 数据模型与 SQL 契约

### 5.1 数据模型（`crates/dbcraft-app/src/agent_job.rs`）

- `AgentJobDraft`：`connection_id`、`original: Option<AgentJobOriginal>`、`page`、`name`、`enabled`、`description`、`category`、`owner_login`、`start_step_id`、`steps`、`schedules`、`alerts`、`notify_level_eventlog/email/netsend/page`、`delete_level`、`notify_email/netsend/page_operator`、`multi_server`、`targets`。
- `AgentJobOriginal`：`name`、`step_ids`、`schedule_names`、`targets`（仅编辑模式写入，用于 `@jobId` 解析与差异删除）。
- `AgentJobStepDraft`：`step_id`、名称、`subsystem`、`command`、`database_name`、`database_user_name`、`proxy_name`、`additional_parameters`、`cmdexec_success_code`、`on_success_action`、`on_success_step_id`、`on_fail_action`、`on_fail_step_id`、`retry_attempts`、`retry_interval`、`os_run_priority`、`output_file_name`、`flags`。
- `AgentJobScheduleDraft`：`name`、`enabled` 与全部 `freq_*` / `active_*` 字段；日期与时间以字符串保存方便编辑，校验与生成时解析为整数。
- `AgentJobAlert`：`name`、`severity`、`message_id`。
- `AgentJobValidationError`：`page: AgentJobPage` + `message: String`，用于自动跳到错误页。
- `AgentJobDialogState`：草稿、当前选中步骤 / 计划下标、步骤子页（基本 / 高级）、多服务器输入框、错误与提示消息、SQL 预览是否展开。
- `AgentJobLogEntry` / `AgentLogDialogState`：日志条目（作业名、运行日期 / 时间、步骤、状态、消息）与日志窗口状态（连接、可选作业过滤、条目、错误）。

### 5.2 字符串与转义

- 所有字符串统一使用现有 `sql_string_literal`（单引号双写）并加 `N` 前缀：`N'nightly''s job'`；标识符类文本（类别 / 作业名 / 步骤名 / 计划名 / 服务器名 / 数据库名 / 操作员 / 所有者 / 代理）同样以字符串参数传递，不拼接 `]` 标识符。
- 预览与执行同一 SQL 文本；执行前通过 `execution_sql()` 去掉独占一行的 `GO` 批分隔符（TDS 批内不能发送 `GO`），其余内容不变。

### 5.3 创建脚本（新建模式）

```sql
USE [msdb]
GO

/****** Object:  Job [name] ******/
BEGIN TRANSACTION
DECLARE @ReturnCode INT
SELECT @ReturnCode = 0
/****** Object:  JobCategory [[Uncategorized (Local)]] ******/
IF NOT EXISTS (SELECT name FROM msdb.dbo.syscategories WHERE name=N'[Uncategorized (Local)]' AND category_class=1)
BEGIN
EXEC @ReturnCode = msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL', @name=N'[Uncategorized (Local)]'
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

END

DECLARE @jobId BINARY(16)
EXEC @ReturnCode =  msdb.dbo.sp_add_job @job_name=N'...',
        @enabled=1,
        @notify_level_eventlog=2,
        @notify_level_email=0,
        @notify_level_netsend=0,
        @notify_level_page=0,
        @delete_level=0,
        @description=N'...',
        @category_name=N'[Uncategorized (Local)]',
        [@owner_login_name=N'...'],
        [@notify_email_operator_name=N'...'],
        [@notify_netsend_operator_name=N'...'],
        [@notify_page_operator_name=N'...'],
        @job_id = @jobId OUTPUT
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

/****** Object:  Step [step_name] ******/
EXEC @ReturnCode = msdb.dbo.sp_add_jobstep @job_id=@jobId, @step_name=N'...',
        @step_id=1,
        @cmdexec_success_code=0,
        @on_success_action=1,
        @on_success_step_id=0,
        @on_fail_action=2,
        @on_fail_step_id=0,
        @retry_attempts=0,
        @retry_interval=0,
        @os_run_priority=0, @subsystem=N'TSQL',
        @command=N'...',
        @database_name=N'master',
        [@database_user_name=N'...'],
        [@additional_parameters=N'...'],
        [@output_file_name=N'...'],
        [@proxy_name=N'...'],
        @flags=0
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = 1
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

/****** Object:  Schedule [name] ******/
EXEC @ReturnCode = msdb.dbo.sp_add_jobschedule @job_id=@jobId, @name=N'...',
        @enabled=1,
        @freq_type=4,
        @freq_interval=1,
        @freq_subday_type=1,
        @freq_subday_interval=0,
        @freq_relative_interval=0,
        @freq_recurrence_factor=0,
        @active_start_date=20261221,
        @active_end_date=99991231,
        @active_start_time=20000,
        @active_end_time=235959
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
COMMIT TRANSACTION
GOTO EndSave
QuitWithRollback:
    IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION
EndSave:
GO
```

规则：

- 可选字段为空时省略对应参数行（所有者、三个操作员、步骤的数据库 / 数据库用户 / 附加参数 / 输出文件 / 代理）；步骤已填写的字段按上表全部输出。
- 没有步骤时不生成 `sp_update_job ... @start_step_id`（保持默认 0）；有计划则全部输出；至少一个目标（默认 `(local)`）。
- 步骤默认 `@step_id` 显式写出并按列表顺序 1..N（新建，或编辑模式下执行过上移 / 下移重编后）；编辑模式未重排时保留原 ID / 新 ID（新增步骤取当前最大 ID + 1）。
- 所有 `EXEC` 后均检查 `IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback`；末尾统一 `COMMIT TRANSACTION` / `QuitWithRollback` / `EndSave`。

### 5.4 更新脚本（编辑模式）

```sql
USE [msdb]
GO

BEGIN TRANSACTION
DECLARE @ReturnCode INT
SELECT @ReturnCode = 0
DECLARE @jobId BINARY(16)
SELECT @jobId = job_id FROM msdb.dbo.sysjobs WHERE name = N'原作业名'
IF @jobId IS NULL
BEGIN
    RAISERROR(N'未找到作业「原作业名」', 16, 1)
    GOTO QuitWithRollback
END

/****** Object:  JobCategory [category] ******/
IF NOT EXISTS (...)
BEGIN
EXEC @ReturnCode = msdb.dbo.sp_add_category ...
...
END

EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId,
        [@new_name=N'新名称',]   -- 仅改名时输出
        @enabled=1,
        @notify_level_eventlog=2,
        @notify_level_email=0,
        @notify_level_netsend=0,
        @notify_level_page=0,
        @delete_level=0,
        @description=N'...',
        @category_name=N'...',
        [@owner_login_name=N'...'],
        [@notify_*_operator_name=N'...']
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

-- 新增步骤（原 step_ids 中不存在）：
EXEC @ReturnCode = msdb.dbo.sp_add_jobstep @job_id=@jobId, @step_id=<id>, ...
-- 已有步骤（保留原 step_id）：
EXEC @ReturnCode = msdb.dbo.sp_update_jobstep @job_id=@jobId, @step_id=<id>, @step_name=..., ...
-- 起始步骤（有步骤取 start_step_id，否则 0）：
EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = <id>
-- 删除已移除的旧步骤（按原 step_id 降序）：
EXEC @ReturnCode = msdb.dbo.sp_delete_jobstep @job_id = @jobId, @step_id = <id>

-- 解除旧计划（每个原计划名）：
EXEC @ReturnCode = msdb.dbo.sp_detach_schedule @job_id = @jobId, @schedule_name = N'...', @delete_unused_schedule = 1
-- 添加当前计划（每个）：
EXEC @ReturnCode = msdb.dbo.sp_add_jobschedule @job_id=@jobId, ...
-- 目标变化时：
EXEC @ReturnCode = msdb.dbo.sp_delete_jobserver @job_id = @jobId, @server_name = N'旧目标'
EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'新目标'

COMMIT TRANSACTION
GOTO EndSave
QuitWithRollback:
    IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION
EndSave:
GO
```

规则：

- 所有执行继续检查 `IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback`。
- 步骤：`原 step_ids` 决定 `ADD` / `UPDATE` / `DELETE`；`sp_add_jobstep` 与 `sp_update_jobstep` 共用同一组步骤参数（`@step_name`、`@subsystem`、`@command`、`@cmdexec_success_code`、`@on_success_action`、`@on_success_step_id`、`@on_fail_action`、`@on_fail_step_id`、`@retry_attempts`、`@retry_interval`、`@os_run_priority`、`@flags` 及可选字段）。顺序：添加新步骤 → 更新已有步骤 → 更新起始步骤 → 删除被移除的旧步骤（降序）。
- 编辑模式调整步骤顺序（上移 / 下移）后，草稿把步骤重新编号为 1..N 并同步动作跳转；保存时按新编号与原 `step_ids` 比较，复用 `sp_update_jobstep` 覆盖对应 ID 的内容并增删差异 ID，起始步骤按新编号写入。
- 计划：清空旧计划关联并重建当前计划（见 §1.3 限制）。
- 目标：`AgentJobOriginal.targets` 与当前目标规范化列表（`(LOCAL)` 视作 `(local)`，忽略大小写去重比较）相同则跳过；不同则删除全部旧目标再添加全部新目标。
- 改名不改变 `@jobId` 解析条件：先按原作业名解析 `@jobId`，再在 `sp_update_job` 中传 `@new_name`。
- 未找到原作业：`RAISERROR` 后跳转回滚，不部分更新。

---

## 6. 校验与错误提示

| 页面 | 规则 | 示例错误文案 |
|---|---|---|
| 常规 | 名称非空 | `作业名称不能为空。` |
| 步骤 | 步骤名非空；步骤名忽略大小写唯一；命令非空；动作 4 的目标存在且非自身；重试次数 / 间隔 >= 0；`-20 <= os_run_priority <= 20`；`start_step_id` 有效 | `步骤名称不能为空。` / `步骤名称「备份」重复。` / `步骤「步骤 1」缺少命令。` / `步骤「步骤 1」的成功跳转目标无效。` / `起始步骤无效。` |
| 计划 | 计划名非空且唯一；日期为合法 `YYYYMMDD`；时间为合法 `HHMMSS`；结束不早于开始；每天间隔 >=1；每周至少一天；每月 1..31；每月相对枚举有效；反复出现 >=1；每日频率枚举有效、间隔 >=1；每日频率间隔模式下结束时间必须晚于开始时间 | `计划名称不能为空。` / `计划「每日」的开始日期必须是合法的 YYYYMMDD。` / `每周计划「每周备份」至少选择一天。` / `每月计划「月报」的日期必须在 1 到 31 之间。` / `计划「高频」的每日频率结束时间必须晚于开始时间。` |
| 通知 | 级别 0..=3；级别 > 0 时对应操作员非空 | `启用电子邮件通知时必须填写操作员名称。` |
| 目标 | 多服务器模式至少一个非空目标；非空唯一 | `请至少添加一个目标服务器。` / `目标服务器「srv1」重复。` / `目标服务器名称不能为空。` |

- 校验顺序：常规 → 步骤 → 计划 → 通知 → 目标；返回第一个 `AgentJobValidationError`，UI 自动切换到 `error.page` 并在顶部显示错误；草稿不丢失。
- 数据库执行返回错误（登录失败 / 权限 / SQL 错误等）：窗口保持打开、草稿保留、顶部显示原始错误文本；不改状态为成功、不关闭窗口。
- 加载编辑数据时解析不到作业定义：状态栏显示 `打开作业「name」失败：未找到作业「name」`，不打开窗口。

---

## 7. 与现有代码的衔接

- `app.rs`：新增 `agent_job_dialog: Option<AgentJobDialogState>`、`agent_log_dialog: Option<AgentLogDialogState>` 字段并在 `new_in` 初始化为 `None`；`update` 中调用 `self.show_agent_job_dialog(ui.ctx())` 与 `self.show_agent_log_dialog(ui.ctx())`。
- `app/agent_job_ui.rs`：重写为「设置」风格模态框：`settings_nav_item` 做左侧扁平导航，`section_card` / `field_row` 做右侧分组卡片，`ghost_button` / `segment_tab` 做扁平操作与子页签，底部原生按钮 + 强调色主按钮；步骤页与计划页为左列表 + 右属性卡片布局；计划编辑拆分为基本信息 / 一次性执行 / 重复频率 / 每日频率 / 持续时间分组。
- `app/agent_log_ui.rs`（新增）：`open_agent_log_dialog`、`show_agent_log_dialog` 与同步加载日志（复用 `connect_mssql_admin`），渲染日志表格模态窗口。
- `sidebar.rs`：
  - `TreeAction` 新增 `AgentJobDemo(u64)`、`EditAgentJob(u64, String)`、`ViewAgentLogs(u64, Option<String>)`；移除 `OpenAgentJob`；`NewAgentJob(u64)` 改为打开新建窗口；`AgentJobDemo` 保持现有演示查询标签。
  - `SQL Server Agent` 节点 / `作业` 文件夹右键菜单「新建作业…」「查看作业日志…」「创建作业示例…」；作业行右键菜单「编辑作业…」「查看作业日志…」；移除「打开详情」；双击作业行直接打开编辑作业窗口（悬停提示「单击选中，双击编辑作业」）。
  - 删除旧作业详情标签代码：`AgentJobTabState`、`TreeAction::OpenAgentJob` 分支、`open_agent_job_tab`、`show_agent_detail_tab`、相关查询标签字段 / 分支与复制保护。
  - 保存成功后调用 `load_agent_jobs_async` 刷新。
- 现有 `mssql_agent_jobs_sql`、`parse_agent_jobs`、`mssql_agent_action_sql`、`format_agent_job_create_sql`、`open_agent_job_create_sql` 保持不变并继续被测试覆盖；旧 `mssql_agent_history_sql` / `parse_agent_history` 移除并由 `mssql_agent_job_logs_sql` / `parse_agent_job_logs` 取代。
- 新模块 `agent_job.rs` 不依赖 egui，便于纯单测；UI 子模块 `app/agent_job_ui.rs`、`app/agent_log_ui.rs` 通过 `use super::*;` 使用现有模态框 / tokens / 排版辅助函数（`modal_frame`、`modal_header`、`modal_pre`、`settings_nav_item`、`panel` 等）。

---

## 8. 交互状态与边界

- 新建窗口打开时为全新草稿；如果已有窗口（例如编辑另一个作业），打开新的入口会替换草稿。
- 切换页面 / 切换选中步骤或计划 / 切换步骤基本-高级子页均不清空草稿；切换选中步骤时步骤子页回到「基本」。
- 删除选中的步骤 / 计划后，选中项重置为列表中相邻项（优先原下标，否则前一项），不越界。
- 修改步骤名称后，引用该步骤的「转到步骤」按 ID 保持，不受名称变化影响。
- 下拉选项使用 id_salt 隔离（`agent-step-subtype`、`agent-step-success-action`、`agent-schedule-freq-type` 等），避免多个步骤 / 计划间状态串扰。
- 窗口在 1440×900 等常见尺寸下保证左侧导航、底部按钮与错误条可见；右侧内容溢出时内部滚动。
- 日志窗口：作业行入口带固定作业过滤，节点入口显示全部作业；刷新失败保留已有条目并可重试；关闭不影响其他窗口与草稿。
- 现有未提交工作（移除详情页/代码里的 `sp_update_job` 复制入口）与本功能不冲突，不恢复已删除的旧入口。

---

## 9. 测试用例矩阵

依据本文生成以下自动化测试；全部在 `cargo test -p dbcraft-app` 中运行（除标注忽略的真机测试）。

### 9.1 纯逻辑 / SQL 测试（`crates/dbcraft-app/src/agent_job.rs`）

| 编号 | 测试函数 | 覆盖条款 | 断言要点 |
|---|---|---|---|
| T-01 | `new_agent_job_draft_defaults_match_ssms` | §4.1/4.5/4.6 | 新建草稿：启用、默认类别、事件日志级别 2、其他通知 0、删除级别 0、本地目标、页面常规、无步骤/计划 |
| T-02 | `agent_job_validation_requires_name_and_valid_steps` | §4.1/4.2/§6 | 空名称、空/重复步骤名、空命令、无效起始步骤、自跳转、重试负数、优先级越界均报对应页面与文案 |
| T-03 | `agent_job_validation_checks_schedule_fields` | §4.3/§6 | 空/重复计划名、非法日期时间、结束早于开始、每周 0 天、每天间隔 0、每月 32 日、反复出现 0、每日间隔 0、每日频率结束时间不晚于开始时间、非法 freq_type、`set_one_time` 切换 |
| T-04 | `agent_job_validation_checks_notifications_and_targets` | §4.5/4.6/§6 | 通知级别越界、级别>0 缺操作员；多服务器空列表、空名、重复名 |
| T-05 | `agent_job_create_sql_matches_ssms_script_style` | §5.2/5.3 | 事务与类别块、`sp_add_job` 字段与单引号转义、步骤参数（含高级字段）、起始步骤、计划全字段、多目标 `sp_add_jobserver`、回滚 / 提交标签 |
| T-06 | `agent_job_create_sql_handles_optional_fields_and_no_steps` | §5.3/§4.5 | 空所有者/操作员/可选步骤字段省略；空类别回落默认；零步骤不更新 start_step_id；通知级别 0 时残留操作员文本也不写入脚本 |
| T-07 | `agent_job_update_sql_rewrites_steps_schedules_and_targets` | §5.3/5.4 | 按原名解析 `@jobId`、改名 `@new_name`、类别确保、`sp_update_job` 通知字段、更新已有步骤 / 新增步骤 / 删除移除步骤（降序）、起始步骤、`sp_detach_schedule` + `sp_add_jobschedule`、目标删除与添加、回滚标签 |
| T-08 | `agent_job_update_sql_keeps_stable_ids_and_skips_unchanged_targets` | §5.4 | 未改名不输出 `@new_name`；已有步骤用 `sp_update_jobstep` 且无 `sp_add_jobstep`/`sp_delete_jobstep`；目标未变不输出 `sp_delete_jobserver`/`sp_add_jobserver`；保留非连续原 step_id |
| T-09 | `agent_job_schedule_summary_describes_frequencies` | §4.3 | 每天 / 每周 / 每月 / 每月相对 / 一次性 / Agent 启动 / CPU 空闲 / 每日频率摘要文案 |
| T-10 | `agent_job_execution_sql_strips_go_batches` | §5.2 | 执行用 SQL 不含独占行 `GO`，保留全部语句与转义内容 |
| T-11 | `agent_job_alerts_query_and_parser_escape_and_describe` | §4.4 | 警报 SQL 作业名转义、通过 `sysalerts.job_id` 关联作业且不引用 `sysnotifications.job_id`；解析 `name/severity/message_id` 并按行生成可展示描述 |
| T-11b | `agent_job_logs_query_and_parser_format_entries` | §4.7 | 全部作业日志 SQL 不带 `WHERE j.name`；作业入口按名称转义过滤；`TOP (200)` / `sysjobhistory` / 倒序排序；解析作业名、时间格式化、步骤标签与状态文案 |

### 9.2 UI / 交互测试（`crates/dbcraft-app/src/app.rs` 的 `app_tests`）

| 编号 | 测试函数 | 覆盖条款 | 断言要点 |
|---|---|---|---|
| T-12 | `mssql_job_dialog_opens_from_tree_action_with_ssms_pages` | §1.2/§2/§3 | `TreeAction::NewAgentJob` 打开对话框、停在常规页；渲染后出现标题、六个页面导航、名称/已启用/描述/类别/所有者、取消/复制脚本/创建按钮与 SQL 预览 |
| T-13 | `mssql_job_dialog_navigates_pages_and_preserves_input` | §3/§8 | 点击导航切换六页并识别页面文案；修改名称 / 描述后切页再切回内容保留 |
| T-14 | `mssql_job_dialog_adds_and_deletes_steps_and_schedules` | §4.2/4.3/§8 | 点击「添加步骤」追加默认步骤并选中；再点生成「步骤 2」；删除后下标回退有效；添加默认计划并选中；删除后清空 |
| T-15 | `mssql_job_dialog_step_advanced_editor_is_exposed` | §4.2 | 选中步骤后可见基本字段；点击「高级」显示成功/失败动作、重试、优先级、输出文件、附加参数等控件 |
| T-16 | `mssql_job_dialog_schedule_controls_and_summary_are_exposed` | §4.3 | 计划页显示安排方式（重复执行 / 一次性）、计划类型、每日频率；选择「只在指定时间一次」时显示 `执行时间` 输入框；间隔模式显示 `间隔 / 开始时间 / 结束时间`；一次性模式显示 `发生日期 / 发生时间`；摘要随模式与频率更新 |
| T-17 | `mssql_job_dialog_notifications_and_targets_are_exposed` | §4.5/4.6 | 通知页显示事件日志、邮件/寻呼/网络发送、自动删除；目标页显示本地/多服务器单选，多服务器模式显示添加目标控件与已有目标行 |
| T-18 | `mssql_job_dialog_validation_error_switches_to_page_and_stays_open` | §6 | 空名称点「创建」→ 留在常规页并显示作业名称为空；切到其他页、有步骤缺命令时点「创建」→ 自动跳到步骤页并显示错误；窗口保持打开、草稿保留 |
| T-19 | `mssql_job_dialog_preview_and_copy_script` | §3/§5 | 合法草稿渲染出现 `USE [msdb]` / `sp_add_job` 等 SQL；点击「复制脚本」显示已复制提示且窗口保持打开 |
| T-20 | `mssql_job_dialog_edit_mode_loads_saved_values_and_update_sql` | §2/§4/§5.4 | 由加载结果构造编辑草稿：标题、原值（步骤/计划/警报/目标/通知）可见；SQL 预览包含 `sp_update_job` / `sp_update_jobstep` / `@jobId` / 计划与目标处理语句 |
| T-21 | `mssql_job_dialog_submit_failure_keeps_open_with_error` | §2/§6 | 合法草稿在没有连接密码配置时点「创建」→ 窗口保持打开、显示错误、草稿字段未丢失 |
| T-22 | `mssql_job_dialog_edit_entry_failure_reports_status` | §2/§6 | 无连接密码时触发 `TreeAction::EditAgentJob` → 不打开窗口，状态栏包含「打开作业」与「缺少密码」 |
| T-23 | `mssql_agent_job_demo_opens_query_tab`（更新为 `AgentJobDemo` 动作） | §2 | 保留原演示脚本查询标签行为，不回归 |
| T-24 | `mssql_job_log_dialog_opens_and_renders_entries` | §4.7/§2 | `TreeAction::ViewAgentLogs` 支持按作业过滤与全部作业；缺少密码时窗口内显示读取错误；渲染表头、时间、步骤、状态、消息；表头刷新/关闭按钮存在 |
| T-25 | `agent_job_update_sql_rejects_missing_original` | §5.4 | 编辑模式缺少原始作业上下文时拒绝生成更新脚本并报常规页错误 |
| T-26 | `agent_job_labels_cover_ssms_values` | §4.2/4.3/§5.2 | 步骤动作 / 子系统 / 计划频率 / 每月相对目标标签与执行脚本去 `GO` 辅助规则 |
| T-27 | `agent_job_move_step_reorders_ids_and_remaps_references` | §4.2/§5.3/§5.4 | 步骤上移 / 下移重编号 1..N，起始步骤与成功/失败跳转目标按新 ID 重映射；创建脚本按新顺序输出；编辑模式重排后按新 ID 覆盖更新已有步骤 |
| T-28 | `mssql_job_dialog_reorders_steps_with_up_down_buttons` | §4.2 | 步骤页显示并可用「上移」「下移」按钮：交换步骤顺序、选中状态跟随、编号与起始步骤同步 |
| T-29 | `agent_job_row_double_click_requests_edit_dialog`（`app/sidebar.rs`） | §2 | 对象树作业行双击选中该作业并发出 `TreeAction::EditAgentJob(连接, 作业名)`，由既有入口打开六页编辑窗口（无密码时状态栏报错） |

### 9.3 测试执行

```powershell
# 全量应用测试（包含以上新增用例与原有回归用例）
.\scripts\cargo.ps1 test -p dbcraft-app
```

真机验证（可选，未配置 `DBCRAFT_MSSQL_*` 时自动跳过）沿用既有 `live_mssql_agent_actions` 模式；本轮没有新增真机必测项，待有可用 SQL Server 实例时用界面创建 / 修改临时作业验收。

---

## 10. 验收标准

1. 按 §9 全部测试通过，`cargo clippy -p dbcraft-app --all-targets -- -D warnings` 无新增警告。
2. 在 MSSQL 连接上可以仅通过界面新建带至少一个 T-SQL 步骤、一个每日计划的作业并看到它出现在作业列表；计划页可以在「重复执行 / 一次性」间切换，选择「只在指定时间一次」时能直接看到并填写「执行时间」，选择间隔频率时能填写开始 / 结束时间与持续时间；
3. 步骤页可以用「上移 / 下移」调整步骤顺序，起始步骤与成功 / 失败跳转目标自动跟随，保存后的更新脚本按新顺序生效；
4. 再次进入「编辑作业…」可改名、改描述、改命令、增删 / 重排步骤与计划并保存；
5. 修改中途取消或校验失败不会产生任何数据库写入；执行失败保留草稿并展示错误。
6. 生成的创建 / 更新脚本复制后可独立在 SSMS 中执行（语法、参数与转义符合 §5）。
7. 在 `SQL Server Agent` / `作业` / 作业行右键「查看作业日志…」可打开设置风格的日志窗口；缺少密码时窗口显示读取错误，有数据时按时间倒序展示最近 200 条实例与步骤结果，且对象树不再提供旧「打开详情」与作业详情标签。

---

## 11. 本轮测试执行记录（2026-12-21）

- `.\scripts\cargo.ps1 test -p dbcraft-app`：`273 passed; 0 failed; 4 ignored`（含本文新增纯逻辑 / SQL 单测与 egui / 对象树交互单测；4 个 ignored 为既有真机测试）。
- `.\scripts\cargo.ps1 test --workspace`：全部 workspace 测试通过（无失败）。
- `cargo clippy -p dbcraft-app --all-targets --no-deps`：`agent_job.rs` / `app/agent_job_ui.rs` 无警告（仓库既有文件存在与本功能无关的历史 lint 提示）。
- 真机 MSSQL 实际建作业 / 改作业需要可用的 SQL Server 实例与 `DBCRAFT_MSSQL_*` 环境，本轮未执行；SQL 结构、转义与保存失败路径已由上述自动化测试覆盖。
