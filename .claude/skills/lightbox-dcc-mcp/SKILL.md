---
name: lightbox-dcc-mcp
description: |
  DCC MCP（DCC Model Context Protocol）生态开发规范——把 Lightbox DCC
  （Maya / 3ds Max 等）接入 AI Agent。核心讲清 dcc_mcp 的仓库分工与真实的
  代码结构（均核实自各仓库 origin/master）：dcc_mcp_maya（Maya 插件——
  把标准 MCP Streamable HTTP server 内嵌进 Maya，含 gateway sidecar 与
  skill 机制）、dcc_mcp_core（基础库——host / ActionRegistry / dispatcher，
  HTTP server 用 Rust/axum 实现）、dcc_mcp_core_semantic（Rust 语义检索）、
  dcc_mcp_3dsmax（3ds Max 插件，部署见 lightbox-3dsmax）、dcc_mcp_server
  （gateway sidecar 二进制）、dcc_mcp_cli / dcc_mcp_rpyc。This skill should
  be used when the user asks "DCC 怎么接 MCP" "Maya/3dsmax 里跑 agent 工具"
  "MCP server 起不来 / gateway 连不上" "怎么给 DCC 加一个 skill/工具"，or
  touches dcc_mcp_* / lightai_dcc_mcp 仓库。(范围：只讲 DCC MCP 接入；DCC 包
  部署见 lightbox-3dsmax / lightbox-dcc，Lightbox 通用包写法见 lightbox-package。)
license: Internal
compatibility: Lightbox 内部环境 (DCC MCP 工具作者)；需已安装 thm 与对应 DCC。
allowed-tools: ""
metadata:
  author: lightbox-dev@group.woa.com
  version: "1.0.0"
  data-classification: internal
  audit-level: low
  category: DCC 集成
  tags: [dcc-mcp, mcp, agent, maya, 3dsmax, dcc]
---

# DCC MCP 接入规范

把 **DCC 软件（Maya / 3ds Max …）** 接入 AI Agent，让 agent 能直接在 DCC 里调工具。
Lightbox 的 DCC MCP 生态围绕一组分工明确的仓库，本 skill 讲清它们的职责与你该改哪个仓库。
所有路径/类名/API 都已对照各仓库 `origin/master` 核实，**括号里没标注"推测"的均为已读源码**。

## 典型用例

用例 1：给 Maya 里的 agent 加一个新工具 / skill
- 触发：「dcc_mcp 怎么加工具」「Maya 里 agent 想做 XXX 操作」
- 步骤：用 `dcc_mcp_maya` 的 **skill 机制**写工具（运行时加载，见「给 Maya 加工具」），
  不是手动继承 core 的 `Action` 子类；跑 `dcc_mcp_maya` 的 E2E 测试（多版本 mayapy）。
- 结果：新工具对 agent 可见、可调用。

用例 2：排查 "MCP server 起不来 / gateway 连不上 / 工具没被发现"
- 触发：「server 起不来」「http://.../mcp 连不上」「工具没出现」
- 步骤：确认 `dcc_mcp_maya` 插件是否加载（`maya/userSetup.py` 注入）、
  `DCC_MCP_MAYA_PORT` / `DCC_MCP_GATEWAY_PORT` 配置是否正确、是否由 sidecar 启了
  gateway、所需 skill 是否已发现加载（hot reload 是否覆盖到）。
- 结果：定位是插件没加载、端口/gateway 配错，还是 skill 没被发现。

用例 3：跨进程/远程驱动 DCC
- 触发：「agent 在外部进程、DCC 在内部进程」「远程跑 DCC 工具」
- 步骤：用 `dcc_mcp_rpyc`（RPYC 跨进程驱动 DCC）；或用 `dcc_mcp_cli`
  直接列工具、调某个 MCP tool（stdio / Streamable HTTP），用于无 UI 自动化测试。
- 结果：外部 agent 进程能驱动内部 DCC 实例执行工具。

## 当前架构（核实自 dcc_mcp_maya master：README + dcc_mcp_maya_plugin.py）

**关键点：现在的 dcc_mcp 是一个内嵌进 DCC 的 MCP server，不是"写 Action 子类被发现"。**

`dcc_mcp_maya` 把一套**标准 MCP Streamable HTTP server**（2025-03-26 spec）直接内嵌进 Maya：

```
Maya (embedded Python)
  └─ dcc_mcp_maya.start_server(port=...)            # 插件 initializePlugin 时调
       └─ MayaHost + BlockingDispatcher / QueueDispatcher
            └─ McpHttpServer (dcc_mcp_core.host，底层是 Rust/axum)
                 POST /mcp ──► ActionRegistry ──► 工具执行
                 GET  /mcp ──► SSE stream
```

- **两种运行模式**：
  - **in-process server**：每个 Maya 实例自带一个 MCP HTTP server（端口 `DCC_MCP_MAYA_PORT`，
    默认 `0` = OS 自动分配），低优先 deferred 到 Maya 主线程空闲时启动，避免卡死启动。
  - **gateway sidecar（默认开）**：插件同时起一个 `dcc-mcp-server` sidecar 子进程，
    维护机器级 gateway（端口 `DCC_MCP_GATEWAY_PORT`，默认 `9765`，LAN 上还暴露 `59765`），
    这个 Maya 实例作为 backend 注册进去。agent 只需连**单一 gateway 端点**
    `http://127.0.0.1:9765/mcp`，由 gateway 发现/路由到具体 DCC 实例
    （`gateway://instances` 资源枚举实例）。设 `DCC_MCP_GATEWAY_PORT=0` 可关掉 gateway。
- **内置工具（builtin，已核实列表）**：`get_session_info`、`new_scene`、`save_scene`、
  `open_scene`、`list_objects`、`get_selection`、`set_selection`、`create_sphere`、
  `create_cube`、`create_cylinder`、`delete_objects`、`set_transform`、`execute_mel`、
  `execute_python`。
- **加自定义工具 = 加 skill**：运行时通过 **skill 机制**加载，由 in-process executor
  （issue #108）或 skill worker 子进程执行；`affinity`（如 `affinity: any` vs `safe-main`）
  决定工具跑在哪个执行器、`timeout_hint_secs` 控超时；**hot reload** 监听 `watched_paths`
  自动重载，不用重启 Maya。这部分封装在 `dcc_mcp_maya` 插件层（`_affinity.py` 等），
  具体 skill 的写法/目录约定**直接读插件源码与其 E2E 测试**，不要凭记忆套用。
- **sidecar 崩溃隔离（RFC #998）**：sidecar 进程随 Maya PID 存活，Maya C++ abort / 模态
  原生对话框导致 in-process executor 无法拦截时，由 gateway 发结构化 `host-died` 信封，
  而不是一串传输错误。

## 仓库分工（均核实自 origin/master 文件树 / package.py / README）

| 仓库 | 命名空间 | 角色（已核实） | 你何时改它 |
|------|----------|----------------|------------|
| `dcc_mcp_maya` | external | Maya 插件：把 MCP Streamable HTTP server 内嵌进 Maya（`maya/plugin/dcc_mcp_maya_plugin.py` + `maya/userSetup.py`），含 gateway sidecar + skill 机制 | **给 Maya 加工具/skill**、排 server/gateway 问题 |
| `dcc_mcp_3dsmax` | external | 3ds Max 插件：给 3ds Max 加 MCP 工具（部署见 lightbox-3dsmax） | **给 3ds Max 加工具** |
| `dcc_mcp_core` | external | 基础库：host / `ActionRegistry` / dispatcher，`McpHttpServer` 底层是 Rust/axum；仍保留 class-based `Action` 作为底层 host 能力，但**不是**给 DCC 加工具的主路径 | 改 host / transport / 底层动作注册 |
| `dcc_mcp_core_semantic` | external | 语义检索依赖（core 的 `requires` 里 `dcc_mcp_core_semantic-0`；core README 提到 Rust/fastembed） | 接入语义检索 |
| `dcc_mcp_server` | external | gateway sidecar 二进制（`dcc-mcp-server`），sidecar spawn 与 gateway 守护 | 改 gateway / sidecar 行为 |
| `dcc_mcp_cli` | external | 命令行：列工具、直接调某个 MCP tool | 写脚本/测试驱动工具 |
| `dcc_mcp_rpyc` | external | 用 RPYC 跨进程驱动 DCC | 跨进程/远程驱动 DCC |
| `lightai_dcc_mcp` | internal | LightAI 场景的 DCC MCP 集成 | LightAI 接入 |

> 仓库都在 `lightbox/external/`（外部包遵循 Lightbox external 打包规范；
> `dcc_mcp_core` 的 `package.py` 已核实：`name="dcc_mcp_core"`、
> `requires=["python-3.7..3.12","dcc_mcp_core_semantic-0"]`、
> `variants=[["python-3.7"],["python-3.8..3.12"]]`，homepage 指向 PyPI）。

## 部署与配置（dcc_mcp_maya，已对照插件 + README 核实）

**安装 / 启动三种方式**：
1. `mayapy -m pip install dcc-mcp-maya` 后 `import dcc_mcp_maya; dcc_mcp_maya.start_server(port=8765)`。
2. 把 `maya/plugin/dcc_mcp_maya_plugin.py` 拷到 `MAYA_PLUG_IN_PATH` 目录，插件加载时 server 自动起。
3. 在 `maya/userSetup.py` 里 `cmds.loadPlugin("dcc_mcp_maya_plugin")`
   （plugin 文件名故意叫 `dcc_mcp_maya_plugin.py` 而非 `dcc_mcp_maya.py`，避免和同名包冲突）。

**常用配置环境变量（已核实）**：
- `DCC_MCP_MAYA_PORT`（默认 `0`，OS 分配；多 Maya 并存时推荐 `0`）
- `DCC_MCP_MAYA_SERVER_NAME`（默认 `maya-mcp`）
- `DCC_MCP_GATEWAY_PORT`（默认 `9765`，设 `0` 关 gateway）
- `DCC_MCP_GATEWAY_NAME` / `DCC_MCP_GATEWAY_REMOTE_PORT` / `DCC_MCP_GATEWAY_REMOTE_HOST`
- `DCC_MCP_REGISTRY_DIR`（FileRegistry JSON 目录）
- `DCC_MCP_MAYA_WINDOW_TITLE`、`DCC_MCP_PYTHON_EXECUTABLE`、`DCC_MCP_PYTHON_INIT_SNIPPET`
- `DCC_MCP_MAYA_FAULTHANDLER`、`DCC_MCP_MAYA_SUPPRESS_CRASH_REPORTER`

**排错优先级**：插件没加载（userSetup 注入 / loadPlugin）→ 端口/gateway 配错 →
sidecar 没起 gateway → skill 没被 hot reload 覆盖到。

> 关于 core 里 class-based `Action`（`Action` / `ActionManager` / `ActionResultModel` /
> `Middleware` / `Events`，namespace `dcc_mcp_core.actions.*`）：它仍是 core 的底层能力，
> core README 仍这么文档化，但**它不是当前给 DCC 加工具的工作方式**——现在走的是
> `dcc_mcp_maya` 的 skill + affinity + hot reload 机制。写协议/底层 host 时才需要碰 core。

## 本地调试（thm / 多版本 E2E）

```python
# dcc_mcp_maya E2E 用 mayapy 多版本跑（maya/userSetup.py 注入插件）
thm_actions = {
    "launch_maya": {
        "command": "thm_maya",                 # noqa: F821
        "requires": ["maya-2024"],             # noqa: F821
    }
}
```

- mayapy 多版本（2022..2025）E2E 矩阵，加上 Docker 多版本。
- `dcc_mcp_cli` 可直接列工具 / 调工具，用于无 UI 的自动化测试。

## 错误处理与注意事项

- **加工具走 skill，不是继承 Action**：给 DCC 加工具用 `dcc_mcp_maya` 的 skill 机制
  （运行时加载 + affinity 路由 + hot reload），core 的 class-based `Action` 是底层 host 能力，
  不是当前主路径。
- **插件注入**：Maya 靠 `maya/userSetup.py` loadPlugin、3ds Max 靠 `userSetup.py` 启动脚本挂插件，
  没注入则 server 不起、工具不会被发现。
- **gateway vs 单实例**：默认 sidecar 会起 gateway（9765），agent 连 gateway；
  设 `DCC_MCP_GATEWAY_PORT=0` 才是每个 Maya 直连。
- **skill/affinity 是插件层话题**：遇到"affinity 不生效 / 工具没被发现"去看 `dcc_mcp_maya`
  插件源码与其 E2E 测试，core 层不负责这些。

## 何时用本 skill

- 把 Maya / 3ds Max 接入 agent、给 DCC 加 MCP 工具/skill
- 排查 MCP server 起不来、gateway 连不上、工具没被发现、插件没注入
- 跨进程/远程驱动 DCC（`dcc_mcp_rpyc`）
- 涉及 dcc_mcp_core / dcc_mcp_maya / dcc_mcp_3dsmax / dcc_mcp_server / lightai_dcc_mcp 仓库
