---
name: lightbox-dcc-mcp
description: 在 Lightbox 中接入或排查 DCC-MCP adapter、工具发现及 gateway/宿主连接。
license: Internal
allowed-tools: ""
metadata:
  author: lightbox-dev@group.woa.com
  version: "1.0.0"
  data-classification: internal
  audit-level: low
  category: DCC 集成
  tags: [dcc-mcp, mcp, agent, maya, 3dsmax, dcc]
---

# Lightbox DCC-MCP 接入

从目标 adapter 的当前源码、锁定依赖及运行时工具发现确认接入契约。开源连字符名称、
内部 Rez 下划线名称和 import 名可能不同；分别核对，不从名称推断仓库 group 或职责。

## 选择工作层

| 任务 | 先读取 |
|---|---|
| 打包/升级 adapter、sidecar 或 CLI | `lightbox-package` 与目标仓库 `rezbuild.py`、依赖声明 |
| 通过 Lightbox 启动并自动加载插件 | `lightbox-dcc-deploy` 与当前 setup/launcher 消费接口 |
| 增加工具或排查工具不可见 | 当前 adapter 的注册实现与测试 |
| server/gateway/宿主连接失败 | [连接与工具发现](references/connection-and-tools.md) |

修改 adapter 时沿实际依赖图检查 core、server、CLI 与可选组件的兼容范围及已发布版本，
只更新受影响节点；不要求所有组件盲目升级到同一版本。构建后的测试、真实宿主调用和
发布验收分别给证据。

## 应用界面路由

DCC-MCP 应用界面观察或输入使用项目自有 `dcc-cua` 与 DCC-MCP `ui-control` 路由。
首次动作前报告 `provider=dcc-cua`、运行时版本、目标 PID 和 HWND；缺少绑定不能动作。
项目路由不可用时修复或报告阻塞，不静默换用通用 Computer Use、Browser/Chrome 插件。
用户明确指定 `dcc-cua` 时，该路由同样覆盖浏览器和非 DCC 应用。仅在用户明确更改
路由要求后才切换。纯代码审查或 CLI/API 检查不需要界面动作。

## Lightbox 集成验收

从正常 THM 启动入口拉起目标宿主，确认所需插件、sidecar 和依赖自动就绪，不把人工
安装步骤留给最终用户。确认实际加载版本和目标实例，再发现并调用任务需要的工具。
连接成功、工具列表可见、宿主动作成功是不同证据；GUI 问题还需对应界面动作验收。
