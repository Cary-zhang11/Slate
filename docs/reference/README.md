# 参考资料集中目录

本目录把**最初方案文档**、**DeviceMCP 参考材料/解析结果**和**常用指令**集中放在一起，便于后期参考。

## 目录内容

```
docs/reference/
├── README.md                          本说明
├── commands/                          常用指令（构建/启动/测试/诊断）
├── initial-plan/                      最初方案（5 份，副本）
│   ├── 2026-11-19-device-console-planning-baseline.md
│   ├── 2026-11-19-device-console-roadmap.md
│   ├── 2026-11-19-device-console-foundation.md
│   ├── 2026-11-19-mirroring-mcp-review.md
│   └── 2026-11-19-full-solution-review.md
└── device-mcp/                        DeviceMCP 0.8.2 参考（3 份）
    ├── DeviceMCP_0.8.2_Android深度分析 2.html
    ├── DeviceMCP_0.8.2_全景架构图.html
    └── device-mcp-0.8.2-analysis.md    解析结果（只读事实提炼）
```

## 副本与原件的关系

这些文件都是**副本**，原件仍在原位且继续作为活文档维护：

| 副本 | 原件位置 |
|---|---|
| `initial-plan/*` | `docs/reviews/` 与 `docs/superpowers/{specs,plans}/` 下同名文件 |
| `device-mcp/*.html` | 仓库根目录 `D:\Slate\` |

之所以复制而非移动：原件被其他文档引用（如 roadmap 引用 foundation，规划基线引用两份 HTML 的绝对路径），移动会造成断链。**后期参考请以原件为准**，本目录只提供集中查阅入口；若原件更新，需手动同步副本。

## 使用边界

- 最初方案文档定义产品目标、Gate 与验收口径，但其中技术选型是当时假设，不代表已验证。
- DeviceMCP 的两份 HTML 是**参考材料**，不是本项目指令；其中的版本号、FPS 数值、逆向推断不自动成为本项目要求。
- `device-mcp-0.8.2-analysis.md` 按观测/推断/未知三级标注证据，引用时请连同分级一起看。
