---
layout: home
title: vx — 通用开发工具管理器
description: 使用统一 Rust CLI 运行 166 个 Starlark Provider 工具链、声明式 vx.toml 项目环境与 MCP / AI Agent 工作流。

hero:
  name: vx
  text: 通用开发工具管理器
  tagline: 一个命令统管所有工具 —— 零手动 PATH 配置、声明式 vx.toml 环境与 166 个 Starlark Provider
  image:
    src: /logo.svg
    alt: vx
  actions:
    - theme: brand
      text: 快速开始
      link: /zh/guide/getting-started
    - theme: alt
      text: CLI 参考
      link: /zh/cli/overview
    - theme: alt
      text: 在 GitHub 上查看
      link: https://github.com/vx-org/vx

features:
  - title: 零配置上手
    details: 开箱即用，无需手动配置 PATH，只需在熟悉命令前加上 vx。
  - title: 按需自动安装
    details: 首次调用时自动解析版本、下载并校验安装所需运行时。
  - title: 项目版本管理
    details: 通过 vx.toml 声明项目依赖，配合 vx.lock 锁定可复现版本。
  - title: 适配 AI Agent 与 MCP
    details: 在 MCP 配置中直接以 vx 启动 npx / uvx；内置 --json、--output-format toon 与 llms.txt。
  - title: 跨平台 Rust 核心
    details: 面向 Windows、macOS、Linux（x86_64 与 aarch64）的轻量原生二进制。
  - title: 166 个 Starlark Provider
    details: 以声明式 provider.star 定义工具下载与运行规则，无需重新编译核心程序。
---

## 我们解决的问题

每次启动新项目或 AI 编程会话，往往都需要重复搭建多套工具链环境：

- 为前端与 MCP 服务安装 Node.js 与 npm/pnpm
- 为自动化脚本配置 Python 与 `uv`
- 在 Windows、macOS 与 Linux 上维护 Go、Rust、CMake 等工具
- 处理团队成员与 CI 之间的版本漂移和 `PATH` 冲突

## 我们的解决方案

只需在你熟悉的命令前加上 `vx`，运行时将按需自动安装并在隔离环境中执行：

```bash
# 不再需要提前手动安装各类运行时：
npx create-react-app my-app     # 需要提前配置 Node.js
uvx ruff check .                # 需要提前配置 Python / uv
go run main.go                  # 需要提前安装 Go

# 保留原有命令与参数，仅添加 vx 前缀：
vx npx create-react-app my-app  # 按需自动安装 Node.js
vx uvx ruff check .             # 按需自动安装 uv
vx go run main.go               # 按需自动安装 Go
```

## 快速安装

::: code-group

```bash [Linux/macOS]
curl -fsSL https://raw.githubusercontent.com/vx-org/vx/main/install.sh | bash
```

```powershell [Windows]
powershell -c "irm https://raw.githubusercontent.com/vx-org/vx/main/install.ps1 | iex"
```

:::

## 面向 AI Agent 与 MCP 客户端

在 MCP 服务器配置中直接调用 `vx`，避免 Agent 因缺少运行时而中断：

```json
{
  "mcpServers": {
    "example-server": {
      "command": "vx",
      "args": ["npx", "-y", "@example/mcp-server@latest"]
    }
  }
}
```

- 机器可读文档索引：[`/llms.txt`](https://vx-org.github.io/vx/llms.txt) · [`/llms-full.txt`](https://vx-org.github.io/vx/llms-full.txt)
- Agent 规范与技能：[`AGENTS.md`](https://github.com/vx-org/vx/blob/main/AGENTS.md) · [`skills/`](https://github.com/vx-org/vx/tree/main/skills)

## VX 组织生态

- [`vx-org/vx`](https://github.com/vx-org/vx) — 核心 CLI、版本解析、`vx.toml` 项目环境与 166 个 Starlark Provider
- [`vx-org/rez-next`](https://github.com/vx-org/rez-next) — 常用 Rez 工作流的 Rust 实现与 `rez-next-runtime` SDK（1.0 前版本，按工作流精选兼容）
- [`vx-org/vx-rez-adapter`](https://github.com/vx-org/vx-rez-adapter) — 连接 VX 与 `rez-next-runtime` 的 Rust 适配层
- [`vx-org/vx-rez-packages`](https://github.com/vx-org/vx-rez-packages) — 共享 schema-v1 Rez 包构建器与原生发布工作流
- [`vx-org/mirrors`](https://github.com/vx-org/mirrors) — 为 130 个 VX Provider 工具提供永久 GitHub Releases 二进制镜像归档
