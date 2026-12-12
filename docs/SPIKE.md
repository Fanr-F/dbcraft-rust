# 控件与性能 Spike 记录

日期：2026-12-13
环境：Windows 11 Pro 26300 / Rust 1.100.1 GNU / GCC 16.2 / eframe 0.37（glow）

## 结论

三块最复杂的界面都有可用的免费开源控件，且能锁在同一 egui 版本：

| 块 | 控件 | 结果 |
| --- | --- | --- |
| SQL 查询编辑 | egui-pop-editors 0.24 | 虚拟化文本、SQL 高亮、行号、中文注释、IME 输入框、异步补全 provider、hover 均正常 |
| 结果网格 | egui-selectable-table 0.9 | 10 万行渲染、排序、框选、Ctrl+C、列宽调整、长文本截断正常 |
| 执行计划 | egui-snarl 0.13 | 节点卡片、成本条、并行徽标、连线、缩放平移、点击属性均可用 |

补全 provider 的 3 个单测通过：`FROM` 后补表名、`u.` 后补列、未知词 hover 返回空。

## 实测数据

| 场景 | 首帧 | 稳态帧 | 进程工作集 | 私有内存 |
| --- | --- | --- | --- | --- |
| 空网格 | 277 ms | 45 ms | 119.5 MB | 60.3 MB |
| 10 万行网格 | 387 ms | 46 ms | 186.4 MB | 128.8 MB |
| 执行计划（空网格） | 103–286 ms | 41–46 ms | — | — |

- release exe：38.8 MB（未 strip、未嵌字体、未压图标）
- 10 万行网格构建：约 110–119 ms
- 执行计划 5 节点，自动布局一次完成
- 本会话没有可见桌面/GPU（系统截屏报 invalid handle），帧时间很可能被软件渲染或后台节流限制，**不能代表正常桌面上的帧率**；需要在真实前台窗口复测。

## 截图

- `artifacts/spike-editor.png`：编辑器 + 中文 + 语法高亮
- `artifacts/spike-grid-dark.png`：10 万行深色网格
- `artifacts/spike-plan-topdown2.png`：执行计划节点图
- 截图由 egui 自带 screenshot 命令生成，路径在 `artifacts/`（已 gitignore）

## 已验证的边界

- 中文 TTF（Deng.ttf / simhei.ttf）可直接加载；`msyh.ttc` 未验证（egui 字体后端对 TTC 支持不确定）
- 0.37 的主题切换必须用 `Context::set_theme` + `set_visuals_of`，只调 `set_visuals` 不会切换面板
- egui-pop-editors 的 `AssistProvider` 是 `Send` 的异步接口，适合把补全计算放到后台线程
- `egui-snarl` 画布初始会把节点位置居中，节点卡片高度可能超出视口；双击空白适配视图，或正式版自算布局并留底部余量
- `egui-selectable-table` 把所有行放在内存里，10 万行约 70 MB；正式版需要限制结果行数或改列式存储

## 下一步

1. 把 EditorPane / GridPane 从 spike 提炼为正式组件
2. SQLite 会话接入连接管理、对象树、查询标签
3. 查询取消与超时、结果分页/上限、导出
4. 在真实前台窗口复测启动、内存和滚动帧率
5. 单文件便携打包（静态 CRT、strip、嵌入 CJK 字体子集）
