---
name: lightbox-dev
description: 为尚未明确领域的 Lightbox 开发请求选择专项 skill；已知领域直接使用对应 skill。
license: Internal
allowed-tools: ""
metadata:
  author: lightbox-dev@group.woa.com
  version: "2.0.0"
  data-classification: internal
  audit-level: low
  category: 入口路由
  tags: [lightbox, 路由, 开发套件]
---

# Lightbox 开发路由

Skill 名单以仓库根 `skills.json` 为唯一来源；不要在本文维护数量或仓库清单。

## 路由表

| 请求意图 | 加载 |
|---|---|
| 判断仓库类型或治理边界 | `lightbox-project-types` |
| THM CLI、tox 环境、包查询 | `thm-usage` |
| Rez 解析、`package.py`、`rezbuild.py/yaml` | `lightbox-package` |
| 外部包版本、源产物、checksum、patch 更新 | `lightbox-package` |
| 外部包 release/tag、注册上传、发布后解析 | `lightbox-ci` |
| 配置查询、继承、合并、本地覆盖 | `lightbox-config` |
| 修改 cfg、给项目/DCC 加包、上架工具 | `lightbox-cfg-updater` |
| 本地构建后在客户端或 DCC 中验证 | `lightbox-local-debug` |
| Conventional Commits、提交整理 | `commit-convention` |
| Orange CI、Stream、构建日志 | `lightbox-ci` |
| 根据 AI/人工 code review 迭代 MR | `lightbox-ci`；整理对应提交时加载 `commit-convention` |
| K8S 服务部署与排障 | `lightbox-k8s-deployment` |
| DCC 通用部署 | `lightbox-dcc-deploy` |
| Maya/Houdini 工具开发 | `lightbox-dcc` |
| 3ds Max 专项部署 | `lightbox-3dsmax` |
| Unreal 专项开发 | `lightbox-unreal` |
| Shelf/客户端入口 | `lightbox-shelf` |
| DCC MCP | `lightbox-dcc-mcp` |
| 公共组件、埋点、Vessel | `lightbox-components` / `lightbox-telemetry` / `vessel-usage` |
| 创建工蜂仓库 | `lightbox-repo-creator` |
| Python 整体升级 | `lightbox-python-upgrade` |
| 实测或 MR 经验沉淀 | `lightbox-feedback-loop` |

## 路由纪律

1. 遵循目标仓库适用的 `AGENTS.md`；按任务读取相关源码、测试或 CI，普通文字修正不要求通读工程。
2. 只加载能覆盖当前任务的专项 skill；跨域时按实际依赖顺序组合。
3. 命令语法归 `thm-usage`，包内容与构建契约归 `lightbox-package`，发布交付归
   `lightbox-ci`，提交规则归 `commit-convention`，其它 skill 只引用，不复制。
4. 项目代号、版本清单、CI 身份、评审人和仓库归属属于动态数据，执行时从当前
   配置、CODEOWNERS、必要评审规则或源码查询，禁止写死个人和本机路径。
5. Monica/MR 人工纠正保留其适用范围；技术主张用当前源码核实，个人选择不升级为全局规则。

## 完成边界

沿用户要求完成实现、相应验证及已授权的交付；不要在首版实现后提前停下。
已有明确授权的本地编辑、检查和修复可连续执行。只在缺少关键输入、权限或触及用户
保留的决定时暂停对应动作；其它独立工作继续。创建仓库的具体确认要求见
`lightbox-repo-creator`，发布验收见 `lightbox-ci`，不把专项门禁套到普通编辑。
