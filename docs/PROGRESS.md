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

## 验证情况

- `cargo test --workspace`：38 个测试全部通过
- `cargo clippy --workspace --all-targets`：零警告
- 实际截图验证（`artifacts/`，已 gitignore）：
  - 主界面、查询结果、多语句切换、格式化
  - 表数据分页、编辑模式、新增行对话框
  - 危险语句确认、取消执行、设置、历史、对象搜索、DDL
  - SQLite 执行计划节点图
  - 静态 release exe 启动与截图
- 便携 exe 依赖检查：只导入 Windows 系统 DLL（UCRT / kernel32 / user32 / opengl32 等）

## 未验证 / 需要环境

- MySQL / MariaDB / MSSQL：本机没有服务或 Docker，旧项目 `.env.local` 也没有可用主机
- 真实前台窗口下的启动时间、滚动帧率、内存
- 中文 IME、125%/150% DPI、多显示器
- Excel / WPS 打开导出的 XLSX

## 建议的下一步

1. **MySQL / MariaDB**：用 `mysql_async` 或 `mysql` crate；增加连接表单（host/port/user/password/database），验证取消、多结果、类型映射。需要一台测试库。
2. **MSSQL**：`mssql` / `tiberius-ng`；命名实例、TLS、取消、Showplan XML。计划图已有 snarl 基础，需补 Showplan 解析和代价 / 缺失索引分析。
3. **SQLite 打磨**：多结果纵向堆叠、列隐藏 / 固定、长文本查看器、服务器端排序、列筛选器、事务面板。
4. **编辑器**：片段 Tab 跳转、转到定义、上下文感知补全、对象定义搜索。
5. **分发**：CJK 字体子集、代码签名、自动更新 / 安装包。

## 约束

- 项目没有 git remote；所有提交只在本地 `D:\Code\craftdb`。
- 工具链全部在项目 `.toolchain`，不写 C 盘。
- egui 系依赖统一 0.37；升级时一起升。
