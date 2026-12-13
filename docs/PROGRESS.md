# CraftDB 进度

更新日期：2026-12-13

## 当前状态

SQLite MVP 可日常使用，便携单文件 exe 约 13.7 MB。MySQL / MariaDB / MSSQL 尚未接入。

## 已完成（按提交顺序）

1. `6e68d91` 初始化 Rust workspace，锁定 egui 0.37，验证编辑器 / 网格 / 执行计划图三块控件
2. `a5175a6` SQLite MVP：连接、对象树、查询标签、编辑器、结果网格、导出、历史、设置、表数据浏览与编辑
3. `ad57a7a` SQL 格式化、多语句结果切换
4. `7861d33` SQLite `EXPLAIN QUERY PLAN` 节点图
5. `ce50c86` 静态 CRT / LTO / strip / 图标，单文件便携 exe
6. `3e6d6e2` XLSX 导出、对象搜索、DDL 查看、默认深色主题
7. `9e450d4` 表数据新增行、删除选中行
8. `f3ee294` clippy 清理
9. `ac0d77f` MSRV 对齐 1.95、系统主题跟随、计划连线测试
10. `cdc25d1` 多语句结果纵向堆叠、单元格查看器、表数据服务端排序、单事务乐观锁
11. `811d7d2` SQL 文件打开 / 保存 / 另存为 / 最近文件、Ctrl+Enter 执行选区或光标语句
12. `bf045ea` 表数据列级类型化筛选，参数化 WHERE，LIKE 转义
13. `b1c837d` SQLite 数据库导出为可恢复 SQL（结构 + 数据 + 索引 / 触发器 / 视图）
14. `2e35ae2` 基础新建表设计器：列编辑、主键 / 自增 / NOT NULL / 默认值、DDL 预览

## 当前能力（第二批）

- 结果区按语句顺序纵向堆叠，每个结果块独立导出 CSV / JSON / INSERT SQL / XLSX
- 双击单元格打开查看器：文本支持换行与复制，BLOB 显示 Hex + ASCII，超大内容截断提示
- 表数据列头点击走服务端 `ORDER BY`；Shift+点击追加多列，列头显示方向与序号
- 表数据编辑、删除整批放入一个 SQLite 事务；任一行影响 0 行（主键 + 原值乐观锁）或 SQL 错误时整体回滚
- 冲突时保留网格中的输入，可重试或「放弃修改」；成功后重新加载当前页
- 网格用隐藏稳定序号抵消控件内部 HashMap 顺序，默认保持 SQL 返回顺序，并让服务端排序不被客户端排序覆盖
- SQL 文件：打开 / 保存 / 另存为、最近 10 个文件、未保存星号；Ctrl+O / Ctrl+S / Ctrl+Shift+S
- Ctrl+Enter 执行选区；无选区时用字符偏移定位光标所在语句，F5 仍执行整个脚本
- 表数据列级筛选：包含 / 等于 / 不等于 / 比较 / NULL，多条件 AND；值按列类型绑定为参数，LIKE 通配符转义
- 表数据查询走 `Session::query_params`，筛选值不拼接进 SQL
- 数据库导出：连接右键或文件菜单生成可恢复 SQL；先建表再写数据，最后建索引 / 触发器 / 视图；`table_xinfo` 跳过生成列和隐藏列
- 新建表：连接右键「新建表…」，列名 / 类型 / 主键 / 自增 / NOT NULL / 默认值，校验并预览 DDL，创建后刷新对象树并打开表数据

## 验证情况

- `cargo test --workspace`：54 个测试全部通过
- `cargo clippy --workspace --all-targets`：零警告
- 实际截图验证（`artifacts/`，已 gitignore）：
  - 主界面、查询结果、多语句纵向堆叠、格式化
  - 单元格查看器：文本 / BLOB Hex
  - 表数据分页、编辑模式、新增行对话框、服务端多列排序、主键只读
  - SQL 文件打开、最近文件、Ctrl+Enter 只执行光标所在语句
  - 表数据列级筛选窗口、多条件 AND、筛选结果 SQL
  - 新建表窗口、SQL 预览、创建后自动打开 `new_table` 数据页
  - 危险语句确认、取消执行、设置、历史、对象搜索、DDL
  - SQLite 执行计划节点图
  - 静态 release exe 启动与截图
- 便携 exe 依赖检查：只导入 Windows 系统 DLL（UCRT / kernel32 / user32 / opengl32 等）
- 数据库导出单测覆盖：从导出 SQL 恢复到新库，校验数据、生成列、视图、触发器和索引

## 未验证 / 需要环境

- MySQL / MariaDB / MSSQL：本机没有服务或 Docker，旧项目 `.env.local` 也没有可用主机
- 真实前台窗口下的启动时间、滚动帧率、内存
- 中文 IME、125%/150% DPI、多显示器
- Excel / WPS 打开导出的 XLSX

## 建议的下一步

1. **MySQL / MariaDB**：用 `mysql_async` 或 `mysql` crate；增加连接表单（host/port/user/password/database），验证取消、多结果、类型映射。需要一台测试库。
2. **MSSQL**：`mssql` / `tiberius-ng`；命名实例、TLS、取消、Showplan XML。计划图已有 snarl 基础，需补 Showplan 解析和代价 / 缺失索引分析。
3. **SQLite 打磨**：多行粘贴 / 撤销、列隐藏 / 固定、事务面板、无主键表 rowid 编辑。
4. **表设计器**：已有新建表；继续补改表 / 删表 / 索引 / 约束 / 视图 / 触发器 UI、SQLite 整表重建。
5. **编辑器**：草稿自动保存 / 崩溃恢复、片段 Tab 跳转、转到定义、上下文感知补全、对象定义搜索。
6. **分发**：CJK 字体子集、代码签名、自动更新 / 安装包。

## 约束

- 项目没有 git remote；所有提交只在本地 `D:\Code\craftdb`。
- 工具链全部在项目 `.toolchain`，不写 C 盘。
- egui 系依赖统一 0.37；升级时一起升。
