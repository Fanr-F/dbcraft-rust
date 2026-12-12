# CraftDB

用 Rust 重写的轻量级 Windows 桌面数据库客户端，目标是替代 `D:\Code\dbcraft`（Electron/TypeScript）。

当前状态：**技术 spike**。先验证编辑器、结果网格、执行计划图三块控件与启动/内存指标，再做 MVP。

## 选型（锁定 egui 0.37）

| 用途 | 组件 | 版本 | 许可 |
| --- | --- | --- | --- |
| UI 框架 | egui + eframe | 0.37 | MIT/Apache |
| SQL 编辑器 | egui-pop-editors | 0.24 | MIT/Apache |
| 结果网格 | egui-selectable-table | 0.9 | MIT |
| 执行计划图 | egui-snarl | 0.13 | MIT/Apache |
| SQLite | rusqlite (bundled) | 0.44 | MIT |
| SQL 解析/格式化 | sqlparser / sqlformat | 后续接入 | MIT/Apache |

0.37 是能同时拿到编辑器、网格、节点图全套的版本。所有 egui 系依赖必须在同一个 0.37 小版本上升级；控件通过适配层隔离，后续可整体升到 0.38。

## 目录

```text
crates/
├─ craftdb-app/      # 正式应用外壳
├─ craftdb-core/     # 会话 trait、值模型、SQLite 实现
├─ craftdb-sql/      # 分句、掩码、安全校验、补全内核
├─ craftdb-storage/  # 便携配置与查询历史
├─ craftdb-export/   # CSV / JSON / INSERT 导出
└─ craftdb-spike/    # 三块控件的技术验证程序
```

## 开发环境（全部在项目内）

本机没有管理员权限，因此工具链不装 C 盘：

- `.toolchain/cargo`、`.toolchain/rustup`：Rust 1.100.1，`x86_64-pc-windows-gnu`
- `.toolchain/msys64/ucrt64`：GCC 16.2（MinGW-w64 UCRT）
- `.toolchain`、`target`、`artifacts` 均已 gitignore

构建：

```powershell
.\scripts\cargo.ps1 build
.\scripts\cargo.ps1 test
.\scripts\spike.ps1
```

`scripts/env.ps1` 会设置 `RUSTUP_HOME`、`CARGO_HOME`、`CARGO_TARGET_DIR`、`CC`、`PATH`，并选择 GNU 目标。直接运行 `cargo` 前需要先 dot-source 它。

## Spike 内容

`craftdb-spike` 有四个页签：

1. **查询编辑**：egui-pop-editors、虚拟化文本、SQL 高亮、异步补全 provider、hover、中文 IME、SQLite 内存库执行与结果预览。
2. **结果网格**：egui-selectable-table，10 万行起步，可重建 25 万行，框选、Ctrl+C、列宽调整。
3. **执行计划**：egui-snarl，按 Showplan 形状自动布局的节点图、成本条、并行徽标、节点属性面板。
4. **指标**：首帧、平均帧时间、网格构建耗时、组件版本。

## Spike 结果

见 `docs/SPIKE.md`：三块控件均已实际渲染，10 万行网格、补全 provider、执行计划节点图通过验证。

## 后续

- 把 SQLite 会话接入正式外壳，替换占位面板
- 按 `prd/FEATURE_MATRIX.md`（旧项目）逐项迁移功能
- 单文件便携打包与体积测量
